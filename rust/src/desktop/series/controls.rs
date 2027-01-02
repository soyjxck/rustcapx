//! Benchmark progress, validation notes and actions for the existing series model.
use super::*;
use crate::desktop::{
    input::{commit_field, slider},
    ui::*,
};
use gpui::{Context, Div, prelude::*};

impl Series {
    pub(super) fn listed_exclusions(&self) -> (usize, &[LeftOut]) {
        let hidden = self.left_out.len().saturating_sub(LISTED_LEFT_OUT);
        (hidden, &self.left_out[hidden..])
    }

    pub(super) fn progress(&self) -> String {
        format!("{} of {} runs", self.rows.len(), self.count)
    }

    fn configure(&self, idle: bool, cx: &mut Context<Desktop>) -> Div {
        let p = colors(cx);
        let mut controls = col();
        let mut runs = row()
            .w_full()
            .child(label(format!("Runs  ·  {}", self.count), 13., p.text).min_w(px(100.)));
        let mut deviation = row()
            .w_full()
            .child(label("Mark deviations over", 13., p.text));
        if idle {
            runs = runs.child(slider(
                "series-runs",
                self.count as f64,
                *RUNS.start() as f64,
                *RUNS.end() as f64,
                1.,
                cx,
                |app, n| app.series.count = n as usize,
            ));
            deviation = deviation
                .child(slider(
                    "series-limit",
                    self.rule.limit_pct,
                    0.1,
                    100.,
                    0.1,
                    cx,
                    |app, n| {
                        app.series.rule.limit_pct = (n * 10.).round() / 10.;
                    },
                ))
                .child(commit_field(
                    "series-limit-value",
                    self.rule.limit_pct.to_string(),
                    ("Mark deviations over, in percent", "0.1–100"),
                    84.,
                    cx,
                    |app, text| {
                        if let Some(n) = app.typed_number(&text, 0.1..=100.) {
                            app.series.rule.limit_pct = n;
                        }
                    },
                ));
        } else {
            deviation = deviation.child(label(self.rule.limit_pct.to_string(), 13., p.muted));
        }
        controls =
            controls
                .child(runs)
                .child(deviation.child(label("% from median", 13., p.muted)));
        let mut metrics = row().flex_wrap();
        for (index, (metric, name)) in [
            (Metric::P1Fps, "P1 FPS"),
            (Metric::AvgFps, "Average"),
            (Metric::P99Ms, "P99 ms"),
        ]
        .into_iter()
        .enumerate()
        {
            metrics = metrics.child(choice(
                ("series-metric", index),
                name,
                self.rule.metric == metric,
                idle,
                cx,
                move |app| app.series.rule.metric = metric,
            ));
        }
        controls
            .child(metrics)
            .child(toggle("series-replace", "Replace outliers", self.replace, idle, cx, |app, value| app.series.replace = value))
            .child(label("When full, the next run replaces the largest deviation until every run is within the limit.", 12., p.muted))
            .child(toggle("series-allow-restart", "Allow game restarts", self.allow_restart, idle, cx, |app, value| {
                app.series.allow_restart = value;
                app.series.epoch = app.series.epoch.wrapping_add(1);
            }))
            .child(label("Match a new PID by executable name and runtime. Select the new window for each run. Different copies with the same name can match.", 12., p.muted))
            .child(toggle("series-auto-combine", "Combine when complete", self.auto_combine, idle, cx, |app, value| app.series.auto_combine = value))
            .child(label("Open a new unsaved group with the selected streams. Save it after review.", 12., p.muted))
            .child(label("Uses present intervals from the busiest stream by frame count. Keep the game, scene and settings consistent. Runs that end well before their duration or lose trace events do not count.", 12., p.muted))
    }

    fn repeat_controls(&self, idle: bool, cx: &mut Context<Desktop>) -> Div {
        let p = colors(cx);
        let mut controls = col()
            .child(toggle("series-automatic", "Repeat automatically", self.automatic, idle, cx, |app, value| app.series.automatic = value))
            .child(label("Start once to fill the remaining runs on the same process. Stop cancels further runs. Replace outliers manually.", 12., p.muted));
        if self.automatic {
            let mut pause = row()
                .w_full()
                .child(label("Pause between runs", 13., p.text));
            if idle {
                pause = pause
                    .child(slider(
                        "series-pause",
                        self.pause_s as f64,
                        *PAUSE.start() as f64,
                        *PAUSE.end() as f64,
                        1.,
                        cx,
                        |app, n| app.series.pause_s = n as u64,
                    ))
                    .child(commit_field(
                        "series-pause-value",
                        self.pause_s.to_string(),
                        ("Pause between runs, in seconds", "1–300"),
                        78.,
                        cx,
                        |app, text| {
                            if let Some(n) = app.typed_whole(&text, PAUSE) {
                                app.series.pause_s = n;
                            }
                        },
                    ));
            } else {
                pause = pause.child(label(self.pause_s.to_string(), 13., p.muted));
            }
            controls = controls
                .child(pause.child(label("s", 13., p.muted)))
                .child(label(
                    "The start delay applies only to the first run.",
                    12.,
                    p.muted,
                ));
        }
        controls
    }

    fn readings(&self, cx: &mut Context<Desktop>) -> Div {
        let p = colors(cx);
        let metric = match self.rule.metric {
            Metric::AvgFps => "average FPS",
            Metric::P99Ms => "P99 ms",
            _ => "P1 FPS",
        };
        let policy = if self.replace {
            "replace outliers"
        } else {
            "mark only"
        };
        let mut list = col().child(label(
            format!(
                "Present timing  ·  {}% from median {metric}  ·  {policy}",
                self.rule.limit_pct
            ),
            12.,
            p.muted,
        ));
        for (i, (run, delta)) in self.rows.iter().zip(self.deviations()).enumerate() {
            let flagged = self.outlier(delta);
            let color = if flagged { p.gold } else { p.text };
            let quality = &run.quality;
            let selection = run.selection;
            let mut name = format!("#{}", i + 1);
            if run.streams > 1 {
                name.push_str(&format!(
                    "  ·  stream {}/{}",
                    selection.run + 1,
                    run.streams
                ));
            }
            let cell = |title: &str, value: String, color| {
                col()
                    .gap(px(3.))
                    .min_w(px(75.))
                    .flex_1()
                    .child(label(title, 11., p.muted))
                    .child(label(value, 13., color))
            };
            let mut line = row()
                .w_full()
                .flex_wrap()
                .gap(px(12.))
                .child(cell("Run", name, color))
                .child(cell(
                    "Length",
                    format!("{:.1} s", quality.length_s),
                    if quality.ended_early { p.gold } else { p.text },
                ));
            for (title, value) in [
                ("Average FPS", run.metrics.avg_fps),
                ("P1 FPS", run.metrics.p1_fps),
                ("P99 ms", run.metrics.p99_ms),
            ] {
                let text = if value.is_finite() {
                    format!("{value:.2}")
                } else {
                    "—".into()
                };
                line = line.child(cell(title, text, p.text));
            }
            let mut deviation = delta
                .map(|n| format!("{n:+.2}%"))
                .unwrap_or_else(|| "—".into());
            if flagged {
                deviation.push_str("  outlier");
            }
            let expanded = self.expanded == Some(selection);
            let caption: String = match quality.notes.len() {
                0 => "Details".into(),
                1 => "1 note".into(),
                count => format!("{count} notes"),
            };
            line = line
                .child(cell("Deviation", deviation, color))
                .child(fold(
                    ("series-detail", i),
                    caption,
                    expanded,
                    cx,
                    move |app| {
                        app.series.expanded = (!expanded).then_some(selection);
                    },
                ))
                .child(button(
                    ("series-view", i),
                    "View",
                    false,
                    true,
                    cx,
                    move |app| app.view_series_run(selection),
                ));
            let mut entry = col()
                .w_full()
                .py(px(8.))
                .border_t_1()
                .border_color(p.border)
                .child(line);
            if expanded {
                entry = entry.child(label(&quality.basis, 12., p.muted));
                for note in &quality.notes {
                    entry = entry.child(label(note, 12., p.gold));
                }
            }
            list = list.child(entry);
        }
        let bursts = self.rows.iter().filter(|r| r.quality.bursts).count();
        if bursts > 0 {
            let runs = if bursts == 1 {
                "1 run shows".to_owned()
            } else {
                format!("{bursts} runs show")
            };
            list = list.child(label(format!("{runs} bursts or frame generation. For visible stutter, compare measured display intervals."), 13., p.gold));
        }
        list
    }

    fn excluded(&self, cx: &mut Context<Desktop>) -> Div {
        let p = colors(cx);
        let (earlier, exclusions) = self.listed_exclusions();
        let mut list = col();
        for (i, run) in exclusions.iter().enumerate() {
            let selection = run.selection;
            list = list.child(
                row()
                    .w_full()
                    .child(
                        label(format!("Not counted  ·  {}", run.reason), 13., p.gold)
                            .flex_1()
                            .min_w(px(0.)),
                    )
                    .child(button(
                        ("series-excluded", i),
                        "View",
                        false,
                        true,
                        cx,
                        move |app| app.view_series_run(selection),
                    )),
            );
        }
        if earlier > 0 {
            list = list.child(label(
                format!("{earlier} earlier ones do not count either."),
                12.,
                p.muted,
            ));
        }
        list.child(label(
            "These recordings stay open. Repeat the run, or pin it in Compare to use it anyway.",
            12.,
            p.muted,
        ))
    }
}

impl Desktop {
    fn view_series_run(&mut self, selection: Selection) {
        self.select(selection);
        self.navigate(Page::Analysis);
    }

    pub(in crate::desktop) fn series_panel(&self, cx: &mut Context<Self>, monitoring: bool) -> Div {
        let p = colors(cx);
        let idle = !self.live.busy();
        let s = &self.series;
        let mut panel = card(p)
            .child(toggle(
                "series-enable",
                "Benchmark series",
                s.enabled,
                idle && !monitoring,
                cx,
                |app, enabled| {
                    app.series.enabled = enabled;
                    app.series.epoch = app.series.epoch.wrapping_add(1);
                },
            ))
            .child(label(
                "Group repeated captures of one target. Each recording stays in the library.",
                12.,
                p.muted,
            ));
        if !s.enabled {
            return panel;
        }
        if monitoring {
            panel = panel.child(label(
                "Monitoring pauses the series. No run is added.",
                13.,
                p.gold,
            ));
        } else if s.rows.len() < s.count {
            panel = panel.child(s.repeat_controls(idle, cx));
        }
        let ready = s.ready();
        let mut progress = row().flex_wrap().child(heading(s.progress(), p));
        if ready {
            progress = progress.child(label("Complete", 13., p.green));
        }
        if let Some(target) = &s.target {
            progress = progress.child(label(
                format!(
                    "{}  ·  {}  ·  {} s",
                    target.setup.source.name(),
                    target.application,
                    target.setup.duration.as_secs()
                ),
                13.,
                p.muted,
            ));
            if s.allow_restart && target.setup.source != Source::Replay {
                progress = progress.child(label("Restarts allowed", 12., p.muted));
            }
        }
        panel = panel.child(progress.child(button(
            "series-reset",
            "Reset series",
            false,
            idle,
            cx,
            |app| app.series.reset(),
        )));
        if s.rows.is_empty() {
            panel = panel.child(s.configure(idle, cx));
        } else {
            panel = panel.child(s.readings(cx));
            if !ready && s.rows.len() == s.count {
                panel = panel.child(label(
                    "Start another run to replace the largest deviation.",
                    12.,
                    p.muted,
                ));
            }
            if ready {
                panel = panel.child(label(
                    "Series complete. Reset to collect another set. Later captures stay separate.",
                    12.,
                    p.muted,
                ));
            }
            let compare = if self.pins.is_empty() {
                "Compare series"
            } else {
                "Replace pins and compare"
            };
            panel = panel.child(
                row()
                    .flex_wrap()
                    .child(button(
                        "series-compare",
                        compare,
                        false,
                        s.rows.len() >= 2,
                        cx,
                        |app| {
                            app.pins = app.series.rows.iter().map(|r| r.selection).collect();
                            app.comparison = None;
                            app.show_report();
                        },
                    ))
                    .child(button(
                        "series-combine",
                        "Combine series",
                        true,
                        ready && !self.jobs.busy(),
                        cx,
                        Self::combine_series,
                    )),
            );
        }
        if !s.left_out.is_empty() {
            panel = panel.child(s.excluded(cx));
        }
        if !s.note.is_empty() {
            panel = panel.child(label(&s.note, 13., p.gold));
        }
        panel
    }
}
