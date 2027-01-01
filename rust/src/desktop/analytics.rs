use super::{Desktop, Page, records::*, theme::*};
use crate::{
    analysis, curves,
    model::{Metrics, Timing},
    plots, report, sensors, synchronization,
};
use egui::{Align, ComboBox, Layout, RichText, Stroke, Ui, vec2};
use std::sync::Arc;

mod delivery;
mod insights;
mod table;

pub(super) struct Comparison {
    keys: Vec<Selection>,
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
    spacing: super::spacing::Spacing,
    inspector: synchronization::Inspector,
    sensor_data: SensorCache,
    insights: Option<crate::insights::Report>,
}

#[derive(Default)]
struct SensorCache {
    track: Option<usize>,
    smooth_s: f64,
    plotted_s: f64,
    series: Vec<(f64, f64)>,
    range: Option<crate::model::Window>,
    summaries: Vec<Option<sensors::SensorSummary>>,
}

impl Charts {
    pub fn reset_run(&mut self) {
        self.run_revision = self.run_revision.wrapping_add(1);
        self.sensor_data = SensorCache::default();
        self.insights = None;
        self.spacing = Default::default();
        self.fit_intervals = false;
    }
}

/// A view changes the entire page. Keep it visually distinct from the timing
/// source buttons, which filter the same data in several views.
fn view_tab<T: Copy + Eq>(ui: &mut Ui, current: &mut T, value: T, label: &str) {
    let pal = colors(ui);
    let active = *current == value;
    let response = ui.add(
        egui::Button::new(RichText::new(label).size(14.).color(if active {
            pal.text
        } else {
            pal.muted
        }))
        .frame(false)
        .selected(active)
        .min_size(vec2(0., 32.)),
    );
    if response.clicked() {
        *current = value;
    }
    if active || response.hovered() {
        let line = response.rect.shrink2(vec2(2., 0.));
        let color = if active { pal.text } else { pal.muted };
        ui.painter().hline(
            line.x_range(),
            line.bottom() - 1.,
            Stroke::new(2_f32, color),
        );
    }
    ui.add_space(6.);
}

fn sample_note(ui: &mut Ui, message: &str) {
    let pal = colors(ui);
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(10, 6))
        .fill(pal.gold.gamma_multiply(0.065))
        .corner_radius(6)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(16., 16.), egui::Sense::hover());
                let p = ui.painter();
                p.circle_stroke(rect.center(), 6.6, Stroke::new(1.3_f32, pal.gold));
                p.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "!",
                    egui::FontId::proportional(12.),
                    pal.gold,
                );
                ui.add(egui::Label::new(RichText::new(message).size(13.).color(pal.gold)).wrap());
            });
        });
}

fn timing_tools(ui: &mut Ui, charts: &mut Charts, fps: f64) {
    let pal = colors(ui);
    let label = format!("Budget  {:.2} ms", 1000. / fps);
    let budget = !charts.hide_budget;
    let accent = if budget { pal.red } else { pal.muted };
    let guide = ui.add(
        egui::Button::new(RichText::new(label).size(13.).color(accent))
            .fill(accent.gamma_multiply(if budget { 0.09 } else { 0.03 }))
            .stroke(Stroke::new(1_f32, accent.gamma_multiply(0.32)))
            .corner_radius(16),
    );
    if guide.on_hover_text(format!("Toggle the dashed reference at {fps:.3} FPS. Adjust it in Frame budget below. It only appears inside the vertical scale.")).clicked() {
        charts.hide_budget = !charts.hide_budget;
    }
    if option(ui, "Fit Y", charts.fit_intervals)
        .on_hover_text(
            "Zoom to the full range of measured frame times. Toggle again to include zero.",
        )
        .clicked()
    {
        charts.fit_intervals = !charts.fit_intervals;
    }
}

fn timing_selector(ui: &mut Ui, current: &mut Timing) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        for (timing, tip) in [
            (Timing::Present, "Intervals between Present calls, including generated events when recorded"),
            (Timing::Display, "Valid changes in display time only. Availability depends on capture source."),
            (Timing::Application, "Uses application timestamps where labels distinguish them. Otherwise uses present intervals."),
        ] {
            if option(ui, timing_label(timing), *current == timing).on_hover_text(tip).clicked() {
                *current = timing;
            }
        }
    });
}

fn detail(ui: &mut Ui, name: &str, value: String) {
    ui.horizontal(|ui| {
        small(ui, name);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).color(colors(ui).text).monospace());
        });
    });
}

fn stat(ui: &mut Ui, label: &str, value: Option<f64>, unit: &str) {
    detail(ui, label, format!("{} {unit}", number(value, 2)));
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

    pub(super) fn run_select(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        let pal = colors(ui);
        let session = self.selected().data.clone();
        let mut new = self.current;
        let width = (ui.available_width() - 204.).max(288.);
        ui.horizontal_wrapped(|ui| {
            ComboBox::from_id_salt("records")
                .width((width * 0.49).min(350.))
                .truncate()
                .selected_text(display_name(&session))
                .show_ui(ui, |ui| {
                    for r in self.records.iter().rev() {
                        let mut label = display_name(&r.data).to_owned();
                        if r.example {
                            label.push_str(lang.text("  ·  Includes synthetic data"));
                        }
                        if ui.selectable_label(new.record == r.id, label).clicked() {
                            new = Selection {
                                record: r.id,
                                run: primary(&r.data),
                            };
                        }
                    }
                });
            ComboBox::from_id_salt("runs")
                .width((width * 0.51).min(450.))
                .truncate()
                .selected_text(run_label(&session.runs[self.current.run], self.current.run))
                .show_ui(ui, |ui| {
                    for (index, run) in session.runs.iter().enumerate() {
                        if ui
                            .selectable_label(index == self.current.run, run_label(run, index))
                            .clicked()
                        {
                            new.run = index;
                        }
                    }
                });
            if self.selected().data.runs[self.current.run].is_synthetic() {
                badge(ui, lang.text("Synthetic"), pal.gold);
            }
            if self.selected().unsaved {
                badge(ui, lang.text("Unsaved"), pal.alternate);
            }
            let pinned = self.pins.contains(&self.current);
            if ui
                .add(
                    egui::Button::new(if pinned {
                        lang.text("Pinned")
                    } else {
                        lang.text("+ Compare")
                    })
                    .selected(pinned),
                )
                .on_hover_text(lang.text("Toggle this run in Compare"))
                .clicked()
            {
                self.pin(self.current);
            }
        });
        self.select(new);
        let warnings = &self.selected().data.warnings;
        if !warnings.is_empty() {
            let notes = if warnings.len() == 1 {
                lang.text("1 import note").to_owned()
            } else {
                lang.message("{} import notes", [warnings.len().to_string()])
            };
            egui::CollapsingHeader::new(RichText::new(notes).color(pal.gold))
                .id_salt(("warnings", self.current.record))
                .show(ui, |ui| {
                    for warning in warnings.iter().take(12) {
                        small(ui, warning);
                    }
                });
        }
    }

    fn range_bar(&mut self, ui: &mut Ui) {
        if let Some(w) = self.range {
            ui.horizontal_wrapped(|ui| {
                badge(
                    ui,
                    &format!("{:.3} – {:.3} s", w.start_s, w.end_s),
                    colors(ui).trace,
                );
                if ui
                    .button("Keep selection")
                    .on_hover_text("Create a new record from the selected interval")
                    .clicked()
                {
                    self.jobs.push(Job::Cut(
                        self.selected().data.clone(),
                        self.current.run,
                        w,
                        false,
                    ));
                }
                if ui
                    .button("Exclude selection")
                    .on_hover_text("Create a new record with the remaining segments")
                    .clicked()
                {
                    self.jobs.push(Job::Cut(
                        self.selected().data.clone(),
                        self.current.run,
                        w,
                        true,
                    ));
                }
                if ui.button("Clear").clicked() {
                    self.range = None;
                }
            });
        }
    }

    pub(super) fn analysis_page(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        let pal = colors(ui);
        self.run_select(ui);
        let session = Arc::clone(&self.selected().data);
        let run = &session.runs[self.current.run];
        ui.horizontal_wrapped(|ui| {
            for (mode, label) in [
                (AnalysisView::Pacing, "Pacing"),
                (AnalysisView::Consistency, "Consistency"),
                (AnalysisView::Sync, "Sync & latency"),
                (AnalysisView::Insights, "Insights"),
            ] {
                view_tab(ui, &mut self.charts.analysis_view, mode, lang.text(label));
            }
            if matches!(
                self.charts.analysis_view,
                AnalysisView::Pacing | AnalysisView::Consistency
            ) {
                ui.separator();
                if self.simulated_pair() {
                    badge(ui, lang.text("Simulated · Present"), pal.alternate);
                } else {
                    timing_selector(ui, &mut self.prefs.timing);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let duration = run
                    .frames
                    .first()
                    .zip(run.frames.last())
                    .map(|(f, l)| l.time_s - f.time_s);
                if ui.available_width() > 145. {
                    small(
                        ui,
                        lang.message(
                            "{} rows  ·  {} s",
                            [run.frames.len().to_string(), number(duration, 2)],
                        ),
                    );
                }
            });
        });
        if self.charts.analysis_view == AnalysisView::Insights {
            let report = self
                .charts
                .insights
                .get_or_insert_with(|| crate::insights::report(run));
            match insights::show(ui, report, lang) {
                Some(insights::Open::Spike(time_s)) => {
                    self.range = Some(crate::model::Window {
                        start_s: time_s - 1.,
                        end_s: time_s + 1.,
                    });
                    self.show_sync();
                }
                Some(insights::Open::Sensor(index)) => {
                    self.sensor_index = index;
                    self.range = None;
                    self.navigate(Page::Sensors);
                }
                None => {}
            }
            return;
        }
        if self.charts.analysis_view == AnalysisView::Sync {
            self.range_bar(ui);
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                synchronization::show(
                    ui,
                    &mut self.charts.inspector,
                    run,
                    self.range,
                    self.charts.run_revision,
                );
            });
            return;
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
        let source = if key.timing == Timing::Application && !a.separated {
            ui.colored_label(pal.gold, "This run cannot separate application and generated frames. Showing present intervals.");
            Timing::Present
        } else {
            key.timing
        };
        if source == Timing::Present && a.pattern.caution() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(pal.gold, a.pattern.reason());
                small(ui, "Present timing can overstate visible stutter.");
                if a.pattern.display_intervals > 0 {
                    if ui.button("Use display timing").clicked() {
                        self.prefs.timing = Timing::Display;
                    }
                } else {
                    small(ui, "No display intervals were measured here.");
                }
            });
        }
        let Some(m) = &a.metrics else {
            delivery::show(ui, a, run);
            self.range_bar(ui);
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                section(ui, "No usable intervals for this selection");
                small(ui, "Check the time range and timing source. This view never substitutes a different series.");
                if ui.button("Show all presents").clicked() {
                    self.prefs.timing = Timing::Present;
                    self.range = None;
                }
            });
            return;
        };
        if self.charts.analysis_view == AnalysisView::Consistency {
            let focus = self
                .charts
                .spacing
                .show(ui, a, &mut self.range, &mut self.prefs.target);
            if focus {
                self.charts.analysis_view = AnalysisView::Pacing;
                ui.scroll_to_rect(
                    egui::Rect::from_min_size(ui.min_rect().min, egui::Vec2::splat(1.)),
                    Some(Align::Min),
                );
            }
            self.range_bar(ui);
            return;
        }
        if let Some(note) = m.sample_warning() {
            sample_note(ui, note);
        }
        metric_row(
            ui,
            &[
                (
                    "Average FPS",
                    number(Some(m.avg_fps), 1),
                    "fps",
                    "Valid frames divided by their summed duration",
                ),
                (
                    "P1 FPS",
                    number(Some(m.p1_fps), 1),
                    "fps",
                    "First percentile of frame rates",
                ),
                (
                    "P99 frame time",
                    number(Some(m.p99_ms), 2),
                    "ms",
                    "99th percentile of valid intervals",
                ),
                (
                    "Stutter time",
                    number(Some(m.stutter_pct), 2),
                    "%",
                    "Share of elapsed time classified as stutter",
                ),
            ],
        );
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section(ui, "Frame times");
                dot(ui, pal.trace);
                small(ui, timing_label(source));
                if ui.available_width() > 530. {
                    ui.add_space(8.);
                    small(ui, "Drag to select  ·  Double-click to reset");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    timing_tools(ui, &mut self.charts, key.target);
                });
            });
            let chart_height = (ui.ctx().content_rect().height() * 0.263).clamp(168., 337.);
            plots::frame_times(
                ui,
                &a.samples,
                plots::FrameView {
                    color: pal.trace,
                    budget: (!self.charts.hide_budget).then_some((1000. / key.target, pal.red)),
                    fit: self.charts.fit_intervals,
                },
                chart_height,
                &mut self.range,
            );
            ui.horizontal_wrapped(|ui| {
                small(ui, format!("{} valid intervals", m.valid));
                if self.charts.fit_intervals {
                    badge(ui, "Fitted scale", pal.neutral);
                }
                if m.missing > 0 {
                    badge(ui, &format!("{} unavailable", m.missing), pal.gold);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{:.2} ms", m.max_ms))
                            .size(13.)
                            .color(pal.text),
                    );
                    small(ui, "Max");
                    ui.separator();
                    ui.label(
                        RichText::new(format!("{:.2} ms", m.mean_ms))
                            .size(13.)
                            .color(pal.text),
                    );
                    small(ui, "Mean");
                });
            });
        });
        if self.range.is_some() {
            self.range_bar(ui);
        }
        let a = self.analysis.as_ref().unwrap();
        let m = a.metrics.as_ref().unwrap();
        let d = &a.diagnostics;
        delivery::show(ui, a, run);
        ui.columns(2, |cols| {
            panel(&cols[0]).show(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    section(ui, "Distribution");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        small(ui, "Intervals by ms");
                    });
                });
                plots::distribution(ui, &a.bins, pal.alternate, 133.);
            });
            panel(&cols[1]).show(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                section(ui, "Pacing details");
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.;
                    ui.spacing_mut().interact_size.y = 23.;
                    detail(ui, "1% low average", format!("{:.1} fps", m.low1_fps));
                    detail(ui, "0.1% low average", format!("{:.1} fps", m.low01_fps));
                    detail(ui, "P99.9 frame time", format!("{:.2} ms", m.p999_ms));
                    detail(ui, "Standard deviation", format!("{:.2} ms", m.stddev_ms));
                    detail(ui, "Stutter count", m.stutter_count.to_string());
                });
            });
        });
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section(ui, "Frame budget");
                ui.add(
                    egui::DragValue::new(&mut self.prefs.target)
                        .range(1.0..=1000.)
                        .speed(0.5)
                        .suffix(" FPS"),
                )
                .on_hover_text("Reference period for analysis. This does not apply a limiter.");
                small(
                    ui,
                    format!(
                        "{}  ·  {:.3} ms target  ·  1 µs allowance",
                        timing_label(source),
                        1000. / key.target
                    ),
                );
            });
            if let Some(b) = &a.target {
                ui.columns(2, |cols| {
                    stat(&mut cols[0], "Frames over budget", Some(b.over_pct), "%");
                    stat(&mut cols[0], "Time over budget", Some(b.over_time_pct), "%");
                    stat(&mut cols[0], "Frames over by >10%", Some(b.major_pct), "%");
                    stat(&mut cols[1], "Mean absolute error", Some(b.error_ms), "ms");
                    stat(&mut cols[1], "Mean successive change", b.step_ms, "ms");
                    stat(&mut cols[1], "GPU efficiency", a.efficiency, "fps/10 W");
                });
            }
            ui.separator();
            section(ui, "Capture details");
            ui.columns(2, |cols| {
                stat(&mut cols[0], "CPU busy", d.cpu_busy_ms, "ms");
                stat(&mut cols[1], "GPU busy", d.gpu_busy_ms, "ms");
            });
            for message in d.insights().iter().take(4) {
                small(ui, message);
            }
        });
        if !session.comment.trim().is_empty() || !session.gpu.is_empty() || !session.cpu.is_empty()
        {
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                section(ui, "Record details");
                for line in [&session.gpu, &session.cpu, &session.comment] {
                    if !line.is_empty() {
                        small(ui, line);
                    }
                }
            });
        }
    }

    pub(super) fn compare_page(&mut self, ui: &mut Ui) {
        let pal = colors(ui);
        if self.pacer.comparing {
            ui.horizontal_wrapped(|ui| {
                badge(ui, "Simulated · Present", pal.alternate);
                small(ui, "Comparing work alone with the paced result.");
                if ui.add(secondary("Back to pacer")).clicked() {
                    self.navigate(Page::Pacer);
                }
                if ui.add(secondary("Return to normal comparison")).clicked() {
                    self.pacer.comparing = false;
                }
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                if self.pins.is_empty() && self.simulated_pair() {
                    badge(ui, "Simulated · Present", pal.alternate);
                } else {
                    timing_selector(ui, &mut self.prefs.timing);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(self.pins.len() >= 2, action(ui, "Combine pinned"))
                        .on_hover_text("Keep each pinned run separate in a new record")
                        .clicked()
                    {
                        let parts = self
                            .pins
                            .iter()
                            .filter_map(|s| {
                                self.find(s.record).map(|r| (Arc::clone(&r.data), s.run))
                            })
                            .collect();
                        self.jobs.push(Job::Merge(parts));
                    }
                    if ui
                        .add_enabled(!self.pins.is_empty(), secondary("Clear pins"))
                        .clicked()
                    {
                        self.pins.clear();
                    }
                });
            });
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
            .is_none_or(|c| c.keys != keys || c.timing != timing)
        {
            self.charts.compare_revision = self.charts.compare_revision.wrapping_add(1);
            let mut fallback = 0;
            let mut caution = 0;
            let metrics = keys
                .iter()
                .filter_map(|&s| {
                    let r = self.find(s.record)?;
                    let run = r.data.runs.get(s.run)?;
                    let actual = analysis::effective_timing(run, timing);
                    fallback += usize::from(actual != timing);
                    if actual == Timing::Present
                        && analysis::presentation_pattern(run, None).caution()
                    {
                        caution += 1;
                    }
                    let name = comparison_label(r, s.run);
                    Some((name, analysis::analyze(run, timing, None)))
                })
                .collect();
            self.comparison = Some(Comparison {
                keys: keys.clone(),
                timing,
                metrics,
                fallback,
                caution,
            });
        }
        ui.horizontal_wrapped(|ui| {
            for (mode, label) in [
                (CompareView::Summary, "Summary"),
                (CompareView::Budgets, "Frame pacing"),
                (CompareView::Curves, "Graphs"),
                (CompareView::Report, "Report & outliers"),
            ] {
                view_tab(ui, &mut self.charts.mode, mode, label);
            }
            if use_record && self.selected().data.runs.len() > 32 {
                small(ui, "Showing the first 32 runs. Pin others below.");
            }
        });
        let c = self.comparison.as_ref().unwrap();
        if let Some(note) = c
            .metrics
            .iter()
            .filter_map(|(_, m)| m.as_ref())
            .min_by_key(|m| m.valid)
            .and_then(Metrics::sample_warning)
        {
            sample_note(ui, &format!("Shortest sample · {note}"));
        }
        if c.caution > 0 {
            ui.colored_label(pal.gold, format!("{} runs show bursts or frame generation. For visible stutter, compare measured display intervals.", c.caution));
        }
        if c.fallback > 0 && c.fallback == c.keys.len() {
            ui.colored_label(
                pal.gold,
                "All selected runs lack separate application timing. Values use present intervals.",
            );
        }
        if c.fallback > 0 && c.fallback < c.keys.len() {
            panel(ui).show(ui, |ui| {
                section(ui, "Different timing sources");
                small(
                    ui,
                    format!("{} of {} runs lack separate application timing. Choose a common timing or change the selection below.", c.fallback, c.keys.len()),
                );
                ui.horizontal(|ui| {
                    if ui.button("Use present timing").clicked() {
                        self.prefs.timing = Timing::Present;
                    }
                    if ui.button("Use display timing").clicked() {
                        self.prefs.timing = Timing::Display;
                    }
                });
            });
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
            let mut combine = None;
            let mut inspect = None;
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let revision = self.charts.compare_revision;
                match self.charts.mode {
                    CompareView::Budgets => {
                        let view = super::budgets::View {
                            sources: &sources,
                            metrics: &c.metrics,
                            timing,
                            revision,
                        };
                        inspect = self.charts.budgets.show(
                            ui,
                            view,
                            &mut self.prefs.target,
                            &mut self.jobs,
                        );
                    }
                    CompareView::Curves => {
                        curves::show(ui, &mut self.charts.curves, &runs, timing, revision)
                    }
                    CompareView::Report => {
                        combine = report::show(ui, &mut self.charts.report, &runs, timing, revision)
                    }
                    CompareView::Summary => {}
                }
            });
            if let Some(selection) = inspect.and_then(|index| keys.get(index).copied()) {
                self.select(selection);
                self.range = None;
                self.show_consistency();
                return;
            }
            if let Some(indices) = combine {
                self.jobs.push(Job::Merge(
                    indices
                        .into_iter()
                        .filter_map(|i| sources.get(i).cloned())
                        .collect(),
                ));
            }
        } else {
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    section(ui, "Average and P1 FPS");
                    if use_record {
                        badge(ui, "Current record", pal.neutral);
                    } else {
                        badge(ui, "Pinned runs", pal.alternate);
                    }
                });
                small(
                    ui,
                    "Full runs, one series per row. Choose pins below to compare across records.",
                );
                let rows = c
                    .metrics
                    .iter()
                    .filter_map(|(name, m)| {
                        m.as_ref().map(|v| (name.as_str(), v.avg_fps, v.p1_fps))
                    })
                    .collect::<Vec<_>>();
                if rows.is_empty() {
                    small(ui, "No intervals in this timing mode.");
                } else {
                    plots::comparison(
                        ui,
                        &rows,
                        (rows.len() as f32 * 62. + 46.).clamp(134., 2100.),
                    );
                }
            });
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                section(ui, "Run details");
                table::show(ui, &c.metrics);
            });
        }
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(ui, "Select runs");
            let mut toggle = None;
            let mut new_baseline = None;
            for r in self.records.iter().rev() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(display_name(&r.data));
                    if r.example {
                        badge(ui, "Includes synthetic data", pal.gold);
                    }
                });
                for (run_id, run) in r.data.runs.iter().enumerate() {
                    let s = Selection {
                        record: r.id,
                        run: run_id,
                    };
                    let mut pinned = self.pins.contains(&s);
                    ui.push_id((r.id, run_id), |ui| {
                        ui.horizontal(|ui| {
                            if ui.checkbox(&mut pinned, run_label(run, run_id)).changed() {
                                toggle = Some(s);
                            }
                            if self.pins.iter().skip(1).any(|v| *v == s)
                                && ui.small_button("Use as baseline").clicked()
                            {
                                new_baseline = Some(s);
                            }
                        });
                    });
                }
            }
            if let Some(s) = toggle {
                self.pin(s);
            }
            if let Some(s) = new_baseline {
                self.pacer.comparing = false;
                self.pins.retain(|v| *v != s);
                self.pins.insert(0, s);
            }
        });
    }

    pub(super) fn sensor_page(&mut self, ui: &mut Ui) {
        let pal = colors(ui);
        self.run_select(ui);
        let session = Arc::clone(&self.selected().data);
        let run = &session.runs[self.current.run];
        if run.sensors.is_empty() {
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                section(ui, "No sensor samples in this run");
                small(ui, "Import a power log below or enable hardware sampling before your next capture.");
            });
        } else {
            self.sensor_index = self.sensor_index.min(run.sensors.len() - 1);
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ComboBox::from_id_salt("sensor_selector")
                        .width(300.)
                        .show_index(ui, &mut self.sensor_index, run.sensors.len(), |i| {
                            let t = &run.sensors[i];
                            format!("{}  ·  {}  {}", t.name, t.kind, t.unit)
                        });
                    let smooth = &mut self.charts.sensor_data.smooth_s;
                    for (label, seconds) in [("Raw", 0.), ("1 s", 1.), ("5 s", 5.), ("10 s", 10.)] {
                        if option(ui, label, *smooth == seconds)
                            .on_hover_text("Moving average for this chart only")
                            .clicked()
                        {
                            *smooth = seconds;
                        }
                    }
                    small(ui, "Gaps stay unfilled");
                });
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
                if !cached.series.is_empty() {
                    plots::timeline(
                        ui,
                        "sensor",
                        &cached.series,
                        &track.unit,
                        pal.neutral,
                        210.,
                        &mut self.range,
                    );
                } else {
                    small(ui, "No available readings.");
                }
                small(ui, &track.key);
            });
            self.range_bar(ui);
            let cached = &mut self.charts.sensor_data;
            if cached.range != self.range || cached.summaries.len() != run.sensors.len() {
                cached.range = self.range;
                cached.summaries = crate::sensor_export::summarize(run, self.range);
            }
            let mut copied = None;
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    section(ui, "Readings");
                    badge(
                        ui,
                        if self.range.is_some() {
                            "Selected interval"
                        } else {
                            "Full run"
                        },
                        pal.trace,
                    );
                    if ui.button("Copy table").clicked() {
                        copied = Some(crate::sensor_export::summary_tsv(
                            &run.sensors,
                            &cached.summaries,
                        ));
                    }
                    if ui
                        .button("Copy samples")
                        .on_hover_text("Copy the selected sensor and time range")
                        .clicked()
                    {
                        let mut bytes = Vec::new();
                        copied = Some(
                            crate::sensor_export::samples(
                                &mut bytes,
                                std::slice::from_ref(&run.sensors[self.sensor_index]),
                                self.range,
                                b'\t',
                            )
                            .and_then(|_| Ok(String::from_utf8(bytes)?)),
                        );
                    }
                });
                if let Some(stats) = cached.summaries[self.sensor_index] {
                    let mut text = format!(
                        "Coverage {:.1}%  ·  Longest gap {:.3} s",
                        100. * stats.coverage,
                        stats.longest_gap_s
                    );
                    if let Some(energy) = stats.energy_j {
                        text.push_str(&format!("  ·  Energy {:.2} J", energy));
                    }
                    if let Some(limit) = stats.gpu_load_limit_pct {
                        text.push_str(&format!(
                            "  ·  GPU load ≥97% in {limit:.0}% of valid readings"
                        ));
                    }
                    small(ui, text);
                }
                table::sensors(ui, &run.sensors, &cached.summaries, &mut self.sensor_index);
            });
            if let Some(result) = copied {
                match result {
                    Ok(tsv) => {
                        ui.ctx().copy_text(tsv);
                        self.inform("Copied sensor data as a tab-separated table.");
                    }
                    Err(error) => self.fail(error),
                }
            }
        }
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(ui, "Attach a power log");
            small(ui, "Align a CSV sensor log with this run. A positive offset shifts the log later. A copy opens for review.");
            ui.horizontal_wrapped(|ui| {
                ui.label("Offset");
                ui.add(egui::DragValue::new(&mut self.power_offset).speed(0.05).range(-86400.0..=86400.0).suffix(" s"));
                if ui.button("Choose CSV…").clicked() {
                    match self.picker(crate::platform::open_file) {
                        Ok(Some(path)) => self.jobs.push(Job::Attach(session.clone(), self.current.run, path, self.power_offset)),
                        Ok(None) => (),
                        Err(e) => self.fail(e),
                    }
                }
                if ui.small_button("Settings").clicked() {
                    self.navigate(Page::Settings);
                }
            });
        });
    }
}
