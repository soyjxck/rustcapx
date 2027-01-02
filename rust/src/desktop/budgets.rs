//! Compare frame delivery independently of the average frame rate.
use super::{
    Desktop,
    analytics::{decimal, note, wrap},
    records::Selection,
    records::{Job, Jobs},
    spacing,
    ui::*,
};
use crate::{
    analysis::{self, Consistency},
    model::{Metrics, Session, Timing},
};
use gpui::{Context, Div, div, prelude::*};
use std::sync::Arc;

type Source = (Arc<Session>, usize);

pub(super) struct View<'a> {
    pub lang: super::language::Language,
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
        view: View<'_>,
        target: f64,
        jobs: &mut Jobs,
        keys: &[Selection],
        cx: &mut Context<Desktop>,
    ) -> Div {
        let p = colors(cx);
        let lang = view.lang;
        let mut page = col().child(spacing::reference(target, view.lang, cx));
        let key = Key {
            revision: view.revision,
            timing: view.timing,
            fps: target,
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
                    cx.notify();
                } else {
                    self.accept(request.measure());
                }
            }

            if self.waiting == Some(key) {
                if jobs.busy() {
                    return page.child(note(lang.text("Calculating frame pacing…"), p));
                }
                return page.child(button(
                    "budgets-retry",
                    lang.text("Retry pacing comparison"),
                    false,
                    true,
                    cx,
                    |s| s.charts.budgets.waiting = None,
                ));
            }
        }
        let Some(batch) = &self.batch else {
            return page;
        };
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

        page=page.child(note(lang.text("Change compares adjacent frame times. Late frames exceed the target by more than 1 µs."),p));
        for (i, ((title, metrics), sample)) in view.metrics.iter().zip(&batch.rows).enumerate() {
            let mut header = wrap().child(heading(format!("{:02}   {title}", i + 1), p));
            if let Some(m) = metrics {
                header = header.child(note(format!("{:.2} FPS", m.avg_fps), p));
            }
            if i == 0 {
                header = header.child(label(lang.text("Baseline"), 12., p.blue));
            } else if let Some((before, after)) =
                baseline.zip(sample.as_ref().and_then(|s| s.mean_step_ms))
            {
                let change = after - before;
                let color = if change.abs() < 0.005 {
                    p.muted
                } else if change < 0. {
                    p.green
                } else {
                    p.gold
                };
                header = header.child(label(
                    lang.message("{} ms vs baseline", [format!("{change:+.2}")]),
                    13.,
                    color,
                ));
            }
            if let Some(&selection) = keys.get(i) {
                header = header.child(button(
                    ("inspect-budget", i),
                    lang.text("Inspect"),
                    false,
                    true,
                    cx,
                    move |s| {
                        s.select(selection);
                        s.range = None;
                        s.show_consistency();
                    },
                ));
            }
            let mut entry = card(p).child(header);
            if let Some(s) = sample {
                let mut grid = wrap();
                for (name, value, max, unit, color) in [
                    (
                        lang.text("Mean frame-to-frame change"),
                        s.mean_step_ms,
                        max_step,
                        "ms",
                        p.accent,
                    ),
                    (
                        lang.text("P99 change"),
                        s.p99_step_ms,
                        max_tail,
                        "ms",
                        p.blue,
                    ),
                    (
                        lang.text("Frames over budget"),
                        Some(s.over.frames_pct),
                        100.,
                        "%",
                        p.gold,
                    ),
                ] {
                    let share = value
                        .filter(|&v| v > 0. && max > 0.)
                        .map_or(0., |v| (v / max).min(1.) as f32);
                    grid = grid.child(
                        col()
                            .gap(px(5.))
                            .min_w(px(140.))
                            .flex_1()
                            .child(note(format!("{name}  ·  {} {unit}", decimal(value, 2)), p))
                            .child(
                                div().w_full().h(px(5.)).bg(p.tile).rounded_full().child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(share))
                                        .rounded_full()
                                        .bg(color),
                                ),
                            ),
                    );
                }
                let unit = if s.longest_over_frames == 1 {
                    "frame"
                } else {
                    "frames"
                };
                let detail = lang.message(
                    "{} of {} late  ·  {}% of time  ·  longest streak {} {}  ·  Mean absolute error {} ms",
                    [s.over.frames.to_string(),s.valid.to_string(),format!("{:.2}",s.over.time_pct),
                    s.longest_over_frames.to_string(),lang.text(unit).into(),format!("{:.2}",s.mean_absolute_error_ms)]
                );

                entry = entry.child(grid).child(note(detail, p)).child(note(
                    lang.message(
                        "Total excess {} ms  ·  Longest late streak {} ms",
                        [
                            format!("{:.3}", s.excess_ms),
                            format!("{:.3}", s.longest_over_ms),
                        ],
                    ),
                    p,
                ));
            } else {
                entry = entry.child(note(lang.text("No intervals for the selected timing."), p));
            }
            page = page.child(entry);
        }
        page.child(note(
            "Each step column scales to its largest value. Late frames use a fixed 0–100% scale.",
            p,
        ))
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
