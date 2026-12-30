//! Compare frame delivery independently of the average frame rate.
use super::{
    records::{Job, Jobs},
    spacing,
    theme::*,
};
use crate::{
    analysis::{self, Consistency},
    model::{Metrics, Session, Timing},
};
use egui::{Align, Color32, Layout, RichText, Sense, Ui};
use std::sync::Arc;

type Source = (Arc<Session>, usize);

pub(super) struct View<'a> {
    pub sources: &'a [Source],
    pub metrics: &'a [(String, Option<Metrics>)],
    pub timing: Timing,
    pub revision: u64,
}

#[derive(PartialEq, Clone, Copy)]
struct Key {
    revision: u64,
    timing: Timing,
    fps: f64,
}

pub(super) struct Request {
    key: Key,
    sources: Vec<Source>,
}

pub(super) struct Batch {
    key: Key,
    rows: Vec<Option<Consistency>>,
}

impl Request {
    pub fn measure(self) -> Batch {
        let rows = self
            .sources
            .iter()
            .map(|(session, index)| {
                let run = session.runs.get(*index)?;
                analysis::run_consistency(run, self.key.timing, None, self.key.fps)
            })
            .collect();
        Batch {
            key: self.key,
            rows,
        }
    }
}

#[derive(Default)]
pub(super) struct Budgets {
    waiting: Option<Key>,
    batch: Option<Batch>,
}

impl Budgets {
    pub fn accept(&mut self, batch: Batch) {
        if self.waiting == Some(batch.key) {
            self.waiting = None;
            self.batch = Some(batch);
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        view: View<'_>,
        target: &mut f64,
        jobs: &mut Jobs,
    ) -> Option<usize> {
        let pal = colors(ui);
        if spacing::reference(ui, target) {
            small(ui, "Release to compare the runs at this reference.");
            return None;
        }
        let key = Key {
            revision: view.revision,
            timing: view.timing,
            fps: *target,
        };
        if self.batch.as_ref().is_none_or(|batch| batch.key != key) {
            if self.waiting != Some(key) {
                self.waiting = Some(key);
                let request = Request {
                    key,
                    sources: view.sources.to_vec(),
                };
                let total = view
                    .sources
                    .iter()
                    .filter_map(|(s, i)| s.runs.get(*i))
                    .map(|r| r.frames.len())
                    .sum::<usize>();
                if total > 50_000 {
                    jobs.push(Job::Budgets(request));
                    ui.ctx().request_repaint();
                } else {
                    self.accept(request.measure());
                }
            }
            if self.waiting == Some(key) {
                if jobs.busy() {
                    small(ui, "Calculating frame pacing…");
                } else if ui.button("Retry pacing comparison").clicked() {
                    self.waiting = None;
                }
                return None;
            }
        }
        let batch = self.batch.as_ref()?;
        let baseline = batch
            .rows
            .first()
            .and_then(Option::as_ref)
            .and_then(|s| s.mean_step_ms);
        let max_step = batch
            .rows
            .iter()
            .flatten()
            .filter_map(|s| s.mean_step_ms)
            .fold(0., f64::max);
        let max_tail = batch
            .rows
            .iter()
            .flatten()
            .filter_map(|s| s.p99_step_ms)
            .fold(0., f64::max);
        small(
            ui,
            "Step measures adjacent intervals. Late frames exceed the reference period by more than 1 µs.",
        );
        let mut inspect = None;
        for (i, ((label, metrics), row)) in view.metrics.iter().zip(&batch.rows).enumerate() {
            ui.separator();
            ui.horizontal(|ui| {
                badge(
                    ui,
                    &format!("{:02}", i + 1),
                    if i == 0 { pal.trace } else { pal.neutral },
                );
                let width = (ui.available_width() - 385.).clamp(155., 420.);
                ui.allocate_ui_with_layout(
                    egui::vec2(width, 24.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(label).strong().color(pal.text))
                                .truncate(),
                        )
                        .on_hover_text(label);
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .button("Inspect")
                        .on_hover_text("Open this full run in Consistency")
                        .clicked()
                    {
                        inspect = Some(i);
                    }
                    if let Some(m) = metrics {
                        ui.monospace(format!("{:.2} FPS", m.avg_fps));
                    }
                    if i == 0 {
                        small(ui, "Baseline");
                    } else if let Some((before, after)) =
                        baseline.zip(row.as_ref().and_then(|s| s.mean_step_ms))
                    {
                        let change = after - before;
                        let color = if change.abs() < 0.005 {
                            pal.muted
                        } else if change < 0. {
                            pal.trace
                        } else {
                            pal.gold
                        };
                        ui.colored_label(color, format!("{change:+.2} ms step"))
                            .on_hover_text("Mean step compared with the first row");
                    }
                });
            });
            let Some(s) = row else {
                small(ui, "No intervals for the selected timing.");
                continue;
            };
            ui.columns(3, |columns| {
                meter(
                    &mut columns[0],
                    "Mean step",
                    s.mean_step_ms,
                    max_step,
                    "ms",
                    pal.trace,
                );
                meter(
                    &mut columns[1],
                    "P99 step",
                    s.p99_step_ms,
                    max_tail,
                    "ms",
                    pal.alternate,
                );
                meter(
                    &mut columns[2],
                    "Late frames",
                    Some(s.over.frames_pct),
                    100.,
                    "%",
                    pal.gold,
                );
            });
            let unit = if s.longest_over_frames == 1 {
                "frame"
            } else {
                "frames"
            };
            let detail = format!(
                "{} of {} late  ·  {:.2}% of time  ·  longest streak {} {unit}  ·  {:.2} ms mean target error",
                s.over.frames,
                s.valid,
                s.over.time_pct,
                s.longest_over_frames,
                s.mean_absolute_error_ms
            );
            small(ui, detail).on_hover_text(format!(
                "Total time beyond budget  {:.3} ms\nLongest late streak by duration  {:.3} ms",
                s.excess_ms, s.longest_over_ms
            ));
        }
        small(
            ui,
            "Each step column scales to its largest value. Late frames use a fixed 0–100% scale.",
        );
        inspect
    }
}

fn meter(ui: &mut Ui, title: &str, value: Option<f64>, max: f64, unit: &str, color: Color32) {
    let pal = colors(ui);
    ui.spacing_mut().item_spacing.y = 3.;
    ui.horizontal(|ui| {
        small(ui, title);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let text = value.map_or_else(|| "—".to_owned(), |v| format!("{v:.2} {unit}"));
            ui.label(RichText::new(text).monospace().color(pal.text));
        });
    });
    let (mut bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 5.), Sense::hover());
    ui.painter().rect_filled(bar, 2., pal.border);
    if let Some(value) = value.filter(|v| *v > 0. && max > 0.) {
        bar.set_width(bar.width() * (value / max).min(1.) as f32);
        ui.painter().rect_filled(bar, 2., color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Frame, Run};

    #[test]
    fn compare_never_bridges_runs_and_discards_late_worker_results() {
        let run = |ms: &[f64]| Run {
            frames: ms
                .iter()
                .enumerate()
                .map(|(i, ms)| Frame {
                    time_s: i as f64 / 100.,
                    present_ms: Some(*ms),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let data = Arc::new(Session {
            runs: vec![run(&[10., 10., 10.]), run(&[6., 14., 6., 14.]), run(&[8.])],
            ..Default::default()
        });
        let sources = (0..3).map(|i| (Arc::clone(&data), i)).collect::<Vec<_>>();
        let key = Key {
            revision: 1,
            fps: 100.,
            timing: Timing::Present,
        };
        let mut comparison = Budgets {
            waiting: Some(key),
            batch: None,
        };
        for old in [
            Key { revision: 0, ..key },
            Key { fps: 120., ..key },
            Key {
                timing: Timing::Display,
                ..key
            },
        ] {
            comparison.accept(
                Request {
                    key: old,
                    sources: sources.clone(),
                }
                .measure(),
            );
            assert!(comparison.batch.is_none());
        }
        comparison.accept(Request { key, sources }.measure());
        let rows = comparison.batch.unwrap().rows;
        assert_eq!(rows[0].as_ref().unwrap().mean_step_ms, Some(0.));
        assert_eq!(rows[1].as_ref().unwrap().mean_step_ms, Some(8.));
        assert_eq!(rows[1].as_ref().unwrap().over.frames, 2);
        assert_eq!(rows[2].as_ref().unwrap().mean_step_ms, None);
        assert_eq!(rows[2].as_ref().unwrap().over.frames, 0);
    }
}
