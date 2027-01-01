//! Pacing experiments. Rendering the page does no waiting and never starts a capture.
use super::{Desktop, Selection, theme::*};
use crate::{
    model::Run,
    pace_lab::{Summary, Trial, Work, probe_with_policy},
    pacer::{PaceSample, Policy},
};
use anyhow::Result;
use egui::{Color32, DragValue, FontId, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use std::{sync::mpsc, time::Duration};

const COLUMNS: usize = 96;
mod chart;
mod check;
mod game;

#[derive(Default)]
pub(super) struct Lab {
    policy: Policy,
    column: Option<Work>,
    first: usize,
    selection: Option<Selection>,
    pattern: Pattern,
    timer: Timer,
    game: game::GameCap,
    check: Option<check::Checked>,
    pub(super) comparing: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Pattern {
    Steady,
    #[default]
    Variable,
    Stalls,
}

impl Pattern {
    /// Durations are independent of the requested rate.
    fn work(self, i: usize) -> f64 {
        match self {
            Self::Steady => 5.,
            Self::Variable => {
                4.5 + (i as f64 * 0.23).sin() * 1.5
                    + ((i * 13) % 7) as f64 * 0.46
                    + if i % 23 == 17 { 4. } else { 0. }
            }
            Self::Stalls if i % 29 == 23 => 29.,
            Self::Stalls => 4.5 + (i % 4) as f64 * 0.5,
        }
    }
}

type Measurement = (Summary, Vec<PaceSample>);

#[derive(Default)]
struct Timer {
    pending: Option<mpsc::Receiver<Result<Measurement>>>,
    last: Option<Result<Measurement>>,
    pinned: Option<Summary>,
}

impl Timer {
    fn start(&mut self, fps: f64, policy: Policy) -> Result<()> {
        if self.pending.is_some() {
            return Ok(());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("rustcapx-pacer-probe".into())
            .spawn(move || {
                let count = (fps * 2.).round().clamp(2., 2000.) as usize;
                let _ = tx.send(probe_with_policy(fps, count, policy));
            })?;
        self.pending = Some(rx);
        self.last = None;
        Ok(())
    }

    fn poll(&mut self) -> bool {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(result) => {
                    self.last = Some(result);
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.last = Some(Err(anyhow::anyhow!("Timer worker stopped unexpectedly")));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        self.pending.is_some()
    }

    fn draw(&mut self, ui: &mut Ui, fps: f64, policy: Policy, busy: bool) {
        let pal = colors(ui);
        if self.poll() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        ui.horizontal_wrapped(|ui| {
            section(ui, "Local timer");
            if self.pending.is_some() {
                dot(ui, pal.neutral);
                small(ui, "Measuring timer waits…");
            } else {
                if ui
                    .add_enabled(!busy, secondary("Test local timer"))
                    .on_disabled_hover_text("Stop capture or replay before testing.")
                    .clicked()
                    && let Err(e) = self.start(fps, policy)
                {
                    self.last = Some(Err(e));
                }
                if self.pending.is_none() && self.last.is_none() {
                    small(
                        ui,
                        "Measure two seconds of CPU waits without a game or GPU workload.",
                    );
                }
            }
        });
        match &self.last {
            Some(Ok((s, samples))) => {
                ui.horizontal_wrapped(|ui| {
                    if s.complete {
                        badge(ui, "Measured", pal.good);
                    } else {
                        badge(ui, "Incomplete", pal.gold);
                    }
                    timer_summary(ui, s);
                });
                for warning in &s.warnings {
                    ui.colored_label(pal.gold, warning);
                }
                spacing(ui, s);
                chart::draw(ui, s, samples);
                ui.horizontal_wrapped(|ui| {
                    let label = if self.pinned.is_some() { "Replace reference" } else { "Keep as reference" };
                    if ui.add_enabled(s.complete, secondary(label))
                        .on_hover_text("Keep these timer statistics while testing another setting. Cleared on exit.")
                        .clicked()
                    {
                        self.pinned = Some(s.clone());
                    }
                    if ui.add(secondary("Copy timer readings"))
                        .on_hover_text("Copy all CPU timer samples as tab-separated text.")
                        .clicked()
                    {
                        ui.ctx().copy_text(chart::table(s, samples));
                    }
                    small(ui, "CPU release times only. Scheduling delays can vary between tests.");
                });
            }
            Some(Err(e)) => {
                ui.colored_label(pal.red, e.to_string());
            }
            None => {}
        }
        if let Some(s) = &self.pinned {
            ui.separator();
            let clear = ui
                .horizontal_wrapped(|ui| {
                    badge(ui, "Reference", pal.alternate);
                    timer_summary(ui, s);
                    ui.small_button("Clear").clicked()
                })
                .inner;
            if clear {
                self.pinned = None;
            } else {
                spacing(ui, s);
            }
        }
    }
}

fn timer_summary(ui: &mut Ui, s: &Summary) {
    small(
        ui,
        format!(
            "{}   ·   {:.3} FPS target   ·   {:.2} FPS achieved   ·   P99 late {:.3} ms   ·   {} waits",
            s.policy.label(),
            s.target_fps,
            s.effective_fps,
            s.p99_late_ms,
            s.samples
        ),
    );
}

fn control_row(ui: &mut Ui, label: &str, contents: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            vec2(86., 28.),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(84.);
                ui.label(RichText::new(label).size(14.).color(colors(ui).text));
            },
        );
        ui.spacing_mut().item_spacing.x = 6.;
        ui.horizontal_wrapped(contents);
    });
}

impl Lab {
    pub(super) fn timer_active(&mut self) -> bool {
        self.timer.poll()
    }
    pub(super) fn source(&self) -> Option<Selection> {
        self.selection
    }
    fn trial(&self, run: &Run, fps: f64) -> Result<Trial> {
        let work: Vec<f64> = match self.column {
            Some(column) => {
                return Trial::from_recording(
                    fps,
                    self.policy,
                    run,
                    column,
                    self.first,
                    run.frames.len().saturating_sub(self.first).min(COLUMNS),
                );
            }
            None => (0..COLUMNS).map(|i| self.pattern.work(i)).collect(),
        };
        Trial::with_policy(fps, &work, self.policy)
    }

    fn controls(
        &mut self,
        ui: &mut Ui,
        rows: usize,
        fps: &mut f64,
        lang: super::language::Language,
    ) {
        control_row(ui, lang.text("Frame limit"), |ui| {
            ui.add(DragValue::new(fps).range(1.0..=1000.0).speed(0.25).max_decimals(4).suffix(" FPS"))
                .on_hover_text(lang.text("Also sets the reference for Analysis and Compare. Changes the simulation and the next local timer test."));
            ui.add_space(4.);
            for rate in [30., 60., 90., 100., 120., 144., 165., 240., 360.] {
                if option(ui, &format!("{rate:.0}"), (*fps - rate).abs() < 0.0001).clicked() {
                    *fps = rate;
                }
            }
        });
        control_row(ui, lang.text("Policy"), |ui| {
            for policy in [Policy::Cadence, Policy::Balanced, Policy::Strict] {
                if option(ui, lang.text(policy.label()), self.policy == policy).clicked() {
                    self.policy = policy;
                }
            }
            ui.add_space(6.);
            small(
                ui,
                match self.policy {
                    Policy::Cadence => {
                        lang.text("Keep the schedule. A late frame can shorten the next interval.")
                    }
                    Policy::Balanced => lang
                        .text("Absorb small wake delays. Reset after late work or a large delay."),
                    Policy::Strict => {
                        lang.text("Allow a full period each time. Late wakes reduce average FPS.")
                    }
                },
            );
        });
        control_row(ui, lang.text("Workload"), |ui| {
            for (label, pattern) in [
                (lang.text("Steady"), Pattern::Steady),
                (lang.text("Variable"), Pattern::Variable),
                (lang.text("Stalls"), Pattern::Stalls),
            ] {
                if option(ui, label, self.column.is_none() && self.pattern == pattern).clicked() {
                    self.column = None;
                    self.pattern = pattern;
                }
            }
            ui.separator();
            small(ui, lang.text("From run"));
            for column in [Work::Gpu, Work::Cpu, Work::Present] {
                if option(ui, lang.text(column.label()), self.column == Some(column)).clicked() {
                    self.column = Some(column);
                }
            }
        });
        if self.column.is_some() {
            let mut row = (self.first + 1).min(rows.max(1));
            control_row(ui, lang.text("First row"), |ui| {
                ui.add(DragValue::new(&mut row).range(1..=rows.max(1)));
                ui.add(egui::Slider::new(&mut row, 1..=rows.max(1)).show_value(false));
                small(
                    ui,
                    lang.message(
                        "of {}   ·   Up to {} consecutive samples",
                        [rows.to_string(), COLUMNS.to_string()],
                    ),
                );
            });
            self.first = row - 1;
        }
    }
}

impl Desktop {
    pub(super) fn pacer_page(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        let pal = colors(ui);
        let mut copy = None;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section(ui, lang.text("Pacing setup"));
                badge(ui, lang.text("Simulation"), pal.alternate);
                small(
                    ui,
                    lang.text("Experiment here without changing a running game."),
                );
            });
            let rows = self.selected().data.runs[self.current.run].frames.len();
            self.pacer.controls(ui, rows, &mut self.prefs.target, lang);
            let busy = self.live.busy() || self.pacer.timer_active();
            self.pacer.game.draw(ui, self.prefs.target, busy, lang);
            let session = self.selected().data.clone();
            check::draw(
                ui,
                &session,
                self.current.run,
                self.prefs.target,
                &mut self.pacer.check,
            );
            if self.pacer.column.is_some() {
                self.run_select(ui);
                if self.pacer.selection != Some(self.current) {
                    self.pacer.first = 0;
                    self.pacer.selection = Some(self.current);
                }
            }
        });
        let run = &self.selected().data.runs[self.current.run];
        let fps = self.prefs.target;
        match self.pacer.trial(run, fps) {
            Ok(trial) => {
                metrics(ui, &trial.summary);
                panel(ui).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        section(ui, "Frame intervals");
                        small(ui, format!("{} samples", trial.frames.len()));
                        ui.add_space(6.);
                        for (label, color) in [("Work", pal.alternate), ("Wait", pal.trace), ("Late frame", pal.gold)] {
                            dot(ui, color);
                            small(ui, label);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            badge(ui, &format!("{:.3} ms budget", trial.summary.budget_ms), pal.text);
                        });
                    });
                    let start = if self.pacer.column.is_some() { self.pacer.first } else { 0 };
                    bars(ui, &trial, start);
                    spacing(ui, &trial.summary);
                    ui.horizontal_wrapped(|ui| {
                        if ui.add(secondary("Open comparison"))
                            .on_hover_text("Open two new synthetic runs for analysis. Source data stays unchanged.")
                            .clicked()
                        {
                            copy = Some(trial.comparison());
                        }
                        small(ui, "Assumes serial work and ideal waits. Display and input latency are unknown.");
                    });
                    for warning in &trial.summary.warnings {
                        ui.colored_label(pal.gold, warning);
                    }
                });
            }
            Err(e) => {
                ui.colored_label(pal.gold, e.to_string());
            }
        }
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.pacer.timer.draw(ui, fps, self.pacer.policy, self.live.busy());
            ui.collapsing("Using a limiter in an application", |ui| {
                small(ui, "A host app can wait once before each Present via the SDK. Vulkan apps can opt in to the explicit layer. Use one limiter at a time. RustCapX never attaches one to another process.");
                small(ui, "To repeat this CPU timer test in a terminal");
                let command = format!(
                    "rustcapx-cli pace --fps {fps:.4} --policy {} --probe {} --json",
                    self.pacer.policy.label().to_lowercase(), (fps * 2.).round() as usize
                );
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("Copy command").clicked() {
                        ui.ctx().copy_text(command.clone());
                    }
                    ui.monospace(command);
                });
            });
        });
        if let Some(data) = copy {
            self.compare_simulation(data);
        }
    }

    fn compare_simulation(&mut self, data: crate::model::Session) {
        self.pacer.selection = Some(self.current);
        self.insert(data, None, true, true);
        self.pacer.comparing = true;
        self.show_budgets();
    }
}

fn spacing(ui: &mut Ui, s: &Summary) {
    small(
        ui,
        format!(
            "Shortest {:.4} ms   ·   {} of {} intervals shorter than the {:.4} ms target by more than {:.0} µs",
            s.min_interval_ms,
            s.short_intervals,
            s.samples,
            s.budget_ms,
            s.spacing_tolerance_ms * 1000.
        ),
    );
}

fn metrics(ui: &mut Ui, s: &Summary) {
    metric_row(
        ui,
        &[
            (
                "Effective rate",
                format!("{:.2}", s.effective_fps),
                "FPS",
                "Count divided by the total simulated time.",
            ),
            (
                "Mean wait",
                format!("{:.2}", s.mean_wait_ms),
                "ms",
                "Average time the limiter would spend waiting per frame.",
            ),
            (
                "P99 interval",
                format!("{:.2}", s.p99_interval_ms),
                "ms",
                "Nearest-rank 99th percentile of the simulated release intervals.",
            ),
            (
                "Worst miss",
                format!("{:.2}", s.peak_late_ms),
                "ms",
                "Largest delay beyond a scheduled deadline.",
            ),
        ],
    );
}

fn bars(ui: &mut Ui, trial: &Trial, first: usize) {
    let pal = colors(ui);
    let s = &trial.summary;
    let height = (ui.ctx().content_rect().height() * 0.205).clamp(145., 245.);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    if !ui.is_rect_visible(rect) || trial.frames.is_empty() {
        return;
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Image,
            ui.is_enabled(),
            format!(
                "{} simulated frames, {:.3} ms budget, {:.3} ms worst miss",
                s.samples, s.budget_ms, s.peak_late_ms
            ),
        )
    });
    let p = ui.painter_at(rect);
    let max = trial
        .frames
        .iter()
        .map(|f| f.interval_ms)
        .fold(s.budget_ms, f64::max)
        * 1.1;
    let plot = crate::plots::milliseconds_grid(&p, rect, max);
    if plot.width() < 10. {
        return;
    }
    let y = |ms: f64| plot.bottom() - (ms / max) as f32 * plot.height();
    let font = FontId::proportional(12.);
    let width = plot.width() / trial.frames.len() as f32;
    let inset = (0.115 * width).min(1.8);
    let pointer = response.hover_pos().filter(|pos| plot.contains(*pos));
    for (i, f) in trial.frames.iter().enumerate() {
        let left = plot.left() + i as f32 * width;
        let right = left + width;
        let focused = pointer.is_some_and(|pos| pos.x >= left && pos.x < right);
        let strength = if focused {
            1.
        } else if pointer.is_some() {
            0.55
        } else {
            0.89
        };
        let span = |from: f64, to: f64, color: Color32| {
            if to > from {
                let bar =
                    Rect::from_min_max(pos2(left + inset, y(to)), pos2(right - inset, y(from)));
                p.rect_filled(bar, 1., color.gamma_multiply(strength));
            }
        };
        span(
            0.,
            f.work_ms,
            if f.late_ms > 0.000_001 {
                pal.gold
            } else {
                pal.alternate
            },
        );
        span(f.work_ms, f.interval_ms, pal.trace);
        if i == 0 || (i + 1) % 24 == 0 || (i + 1 == s.samples && i > 0 && s.samples % 24 > 8) {
            // Keep long sample indices entirely inside the chart, including
            // selections taken from the end of a large run.
            let text = format!("{}", first + i + 1);
            let label = p.layout_no_wrap(text, font.clone(), pal.muted);
            let room = (rect.width() - label.size().x).max(0.);
            let x = (left + 0.5 * (width - label.size().x)).clamp(rect.left(), rect.left() + room);
            p.galley(pos2(x, plot.bottom() + 5.), label, pal.muted);
        }
        if focused {
            p.rect_stroke(
                Rect::from_x_y_ranges(left..=right, plot.y_range()),
                2.,
                Stroke::new(1_f32, pal.text),
                egui::StrokeKind::Inside,
            );
            response.clone().on_hover_ui(|ui| {
                ui.label(RichText::new(format!("Frame {}", first + i + 1)).strong());
                ui.monospace(format!(
                    "Work    {:.3} ms\nWait    {:.3} ms\nTotal   {:.3} ms\nLate    {:.3} ms\nSkipped {} slots",
                    f.work_ms, f.wait_ms, f.interval_ms, f.late_ms, f.skipped_slots
                ));
            });
        }
    }
    let budget = y(s.budget_ms);
    p.hline(
        plot.x_range(),
        budget,
        Stroke::new(2.6_f32, pal.base.gamma_multiply(0.78)),
    );
    p.hline(plot.x_range(), budget, Stroke::new(1.1_f32, pal.text));
    p.circle_filled(pos2(plot.right(), budget), 2.5, pal.text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_the_limit_keeps_the_same_input_and_no_worker() {
        let model = Lab::default();
        let run = Run::default();
        let a = model.trial(&run, 60.).unwrap();
        let b = model.trial(&run, 240.).unwrap();
        assert_eq!(a.frames.len(), COLUMNS);
        assert!(
            a.frames
                .iter()
                .zip(&b.frames)
                .all(|(x, y)| x.work_ms == y.work_ms)
        );
        assert!(a.summary.mean_wait_ms > b.summary.mean_wait_ms);
        assert!(model.timer.pending.is_none());
    }

    #[test]
    fn capture_shortcut_checks_the_timer_even_away_from_the_pacer_page() {
        let mut app = Desktop::default();
        app.prefs.source = crate::desktop::settings::Source::Replay;
        app.prefs.delay_s = 10;
        let (tx, rx) = mpsc::sync_channel(1);
        app.pacer.timer.pending = Some(rx);
        app.toggle_capture();
        assert!(!app.live.busy());
        tx.send(Err(anyhow::anyhow!("test ended"))).unwrap();
        app.toggle_capture();
        assert!(app.live.busy());
        assert!(app.pacer.timer.pending.is_none());
        app.toggle_capture();
    }

    #[test]
    fn comparison_keeps_pins_timing_and_unsaved_source() {
        let mut app = Desktop::default();
        app.records[0].unsaved = true;
        let original = app.current;
        app.pin(original);
        app.pacer.column = Some(Work::Gpu);
        app.pacer.first = 12;
        app.prefs.timing = crate::model::Timing::Display;
        app.compare_simulation(Trial::new(120., &[5., 8., 7.]).unwrap().comparison());
        assert!(app.pacer.comparing);
        assert_eq!(app.pins, [original]);
        assert_eq!(app.prefs.timing, crate::model::Timing::Display);
        assert_eq!(app.selected().data.runs.len(), 2);
        assert!(app.selected().unsaved);
        assert_eq!(app.selected_timing(), crate::model::Timing::Present);
        let paced = Selection {
            record: app.current.record,
            run: 1,
        };
        app.select(paced);
        app.show_consistency();
        assert_eq!(app.selected_timing(), crate::model::Timing::Present);
        app.select_page(crate::desktop::Page::Pacer);
        assert_eq!(app.current, original);
        assert_eq!(app.pacer.first, 12);
        assert_eq!(app.selected_timing(), crate::model::Timing::Display);
        assert!(app.selected().unsaved);
        assert!(!app.pacer.comparing);
    }

    #[test]
    fn trace_never_wraps_to_the_start() {
        let data = super::super::records::example();
        let run = &data.runs[0];
        let model = Lab {
            column: Some(Work::Gpu),
            first: run.frames.len() - 2,
            ..Lab::default()
        };
        let trial = model.trial(run, 120.).unwrap();
        assert_eq!(trial.frames.len(), 2);
        assert_eq!(
            Some(trial.frames[0].work_ms),
            run.frames[model.first].gpu_busy_ms
        );
    }
}
