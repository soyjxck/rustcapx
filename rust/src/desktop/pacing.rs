//! Pacing experiments. Rendering the page does no waiting and never starts a capture.
use super::{
    Desktop, Selection,
    input::{commit_field, slider},
    language::Language,
    ui::*,
};
use crate::{
    model::Run,
    pace_lab::{Summary, Trial, Work, probe_with_policy},
    pacer::{PaceSample, Policy},
};
use anyhow::Result;
use gpui::{ClipboardItem, ClipboardKind, Context, Div, Role, Stateful, div, prelude::*};
use std::{
    sync::{Arc, mpsc},
    time::Duration,
};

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
    guide_open: bool,
    check_open: bool,
    sdk_open: bool,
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

type Measurement = (Summary, Arc<[PaceSample]>);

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
                let result = probe_with_policy(fps, count, policy)
                    .map(|(summary, rows)| (summary, rows.into()));
                let _ = tx.send(result);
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

    fn pin(&mut self) {
        if let Some(Ok((summary, _))) = &self.last
            && summary.complete
        {
            self.pinned = Some(summary.clone());
        }
    }

    fn draw(&self, busy: bool, lang: Language, cx: &mut Context<Desktop>) -> Div {
        let pal = colors(cx);
        let mut header = row()
            .flex_wrap()
            .child(heading(lang.text("Local timer"), pal));
        if self.pending.is_some() {
            header = header.child(label(lang.text("Measuring timer waits…"), 13., pal.blue));
        } else {
            let hint = if busy {
                lang.text("Stop capture or replay before testing.")
            } else {
                lang.text("Measure two seconds of CPU waits without a game or GPU workload.")
            };
            header = header.child(
                button_with_context(
                    "pace-test-timer",
                    lang.text("Test local timer"),
                    false,
                    !busy,
                    cx,
                    Desktop::start_timer_test,
                )
                .help(hint),
            );
            if busy || self.last.is_none() {
                header = header.child(caption(hint, pal));
            }
        }
        let mut body = card(pal).child(header);
        match &self.last {
            Some(Ok((s, samples))) => {
                let status = if s.complete {
                    label(lang.text("Measured"), 13., pal.green)
                } else {
                    label(lang.text("Incomplete"), 13., pal.gold)
                };
                body = body.child(
                    row()
                        .flex_wrap()
                        .child(status)
                        .child(timer_summary(s, lang, pal)),
                );
                for warning in &s.warnings {
                    body = body.child(label(warning, 13., pal.gold));
                }
                let pin = if self.pinned.is_some() {
                    "Replace reference"
                } else {
                    "Keep as reference"
                };
                body = body
                    .child(spacing(s, lang, pal))
                    .child(chart::timer(s, Arc::clone(samples), pal))
                    .child(
                        row()
                            .flex_wrap()
                            .child(button(
                                "pace-pin-timer",
                                lang.text(pin),
                                false,
                                s.complete,
                                cx,
                                |app| app.pacer.timer.pin(),
                            ).help(lang.text("Keep these timer statistics while testing another setting. Cleared on exit.")))
                            .child(button_with_context(
                                "pace-copy-timer",
                                lang.text("Copy timer readings"),
                                false,
                                true,
                                cx,
                                |app, cx| {
                                    if let Some(Ok((summary, samples))) = &app.pacer.timer.last {
                                        cx.write_clipboard(
                                            ClipboardKind::Standard,
                                            ClipboardItem::new_string(chart::table(
                                                summary, samples,
                                            )),
                                        );
                                    }
                                },
                            ).help(lang.text("Copy all CPU timer samples as tab-separated text.")))
                            .child(caption(
                                lang.text("CPU release times only. Scheduling delays can vary between tests."),
                                pal,
                            )),
                    );
            }
            Some(Err(e)) => body = body.child(label(e.to_string(), 13., pal.red)),
            None => {}
        }
        if let Some(s) = &self.pinned {
            body = body
                .child(
                    row()
                        .flex_wrap()
                        .child(label(lang.text("Reference"), 13., pal.blue))
                        .child(timer_summary(s, lang, pal))
                        .child(button(
                            "pace-clear-timer",
                            lang.text("Clear"),
                            false,
                            true,
                            cx,
                            |app| app.pacer.timer.pinned = None,
                        )),
                )
                .child(spacing(s, lang, pal))
                .child(caption(
                    lang.text("This reference is kept until you clear it or exit RustCapX."),
                    pal,
                ));
        }
        body
    }
}

fn caption(text: impl Into<String>, pal: Palette) -> Div {
    label(text, 12.5, pal.muted)
}

fn copy_button(
    id: &'static str,
    title: &str,
    text: String,
    cx: &mut Context<Desktop>,
) -> Stateful<Div> {
    button_with_context(id, title, false, true, cx, move |_, cx| {
        cx.write_clipboard(
            ClipboardKind::Standard,
            ClipboardItem::new_string(text.clone()),
        );
    })
}

fn timer_summary(s: &Summary, lang: Language, pal: Palette) -> Div {
    caption(
        lang.message(
            "{}   ·   {} FPS target   ·   {} FPS achieved   ·   P99 late {} ms   ·   {} waits",
            [
                lang.text(s.policy.label()).to_owned(),
                format!("{:.3}", s.target_fps),
                format!("{:.2}", s.effective_fps),
                format!("{:.3}", s.p99_late_ms),
                s.samples.to_string(),
            ],
        ),
        pal,
    )
}

fn control_row(title: &str, pal: Palette) -> Div {
    row()
        .flex_wrap()
        .child(label(title, 14., pal.text).min_w(px(90.)))
}

impl Lab {
    /// Poll without blocking, even when a shortcut fires on another page.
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

    fn sync_selection(&mut self, current: Selection, rows: usize) {
        if self.column.is_some() {
            if self.selection != Some(current) {
                self.first = 0;
                self.selection = Some(current);
            }
            self.first = self.first.min(rows.saturating_sub(1));
        }
    }

    fn controls(&self, rows: usize, fps: f64, lang: Language, cx: &mut Context<Desktop>) -> Div {
        let pal = colors(cx);
        let mut limits = control_row(lang.text("Target FPS"), pal)
            .child(commit_field(
                "pace-frame-limit",
                super::settings::rate_text(fps),
                (lang.text("Target FPS"), "FPS"),
                110.,
                cx,
                |app, text| {
                    if let Some(rate) = app.typed_rate(&text) {
                        app.prefs.target = rate;
                    }
                },
            ))
            .child(caption("FPS", pal));
        for rate in [30., 60., 90., 100., 120., 144., 165., 240., 360.] {
            limits = limits.child(choice(
                ("pace-limit", rate as usize),
                format!("{rate:.0}"),
                (fps - rate).abs() < 0.0001,
                true,
                cx,
                move |app| app.prefs.target = rate,
            ));
        }

        let mut policies = control_row(lang.text("Policy"), pal);
        for policy in [Policy::Cadence, Policy::Balanced, Policy::Strict] {
            policies = policies.child(choice(
                ("pace-policy", policy as usize),
                lang.text(policy.label()),
                self.policy == policy,
                true,
                cx,
                move |app| app.pacer.policy = policy,
            ));
        }
        policies = policies.child(caption(
            lang.text(match self.policy {
                Policy::Cadence => "Keep the schedule. A late frame can shorten the next interval.",
                Policy::Balanced => {
                    "Absorb small wake delays. Reset after late work or a large delay."
                }
                Policy::Strict => "Allow a full period each time. Late wakes reduce average FPS.",
            }),
            pal,
        ));

        let mut workloads = control_row(lang.text("Workload"), pal);
        for (title, pattern) in [
            ("Steady", Pattern::Steady),
            ("Variable", Pattern::Variable),
            ("Stalls", Pattern::Stalls),
        ] {
            workloads = workloads.child(choice(
                ("pace-pattern", pattern as usize),
                lang.text(title),
                self.column.is_none() && self.pattern == pattern,
                true,
                cx,
                move |app| {
                    app.pacer.column = None;
                    app.pacer.pattern = pattern;
                },
            ));
        }
        workloads = workloads.child(caption(lang.text("From run"), pal).ml_2());
        for column in [Work::Gpu, Work::Cpu, Work::Present] {
            workloads = workloads.child(choice(
                ("pace-work", column as usize),
                lang.text(column.label()),
                self.column == Some(column),
                true,
                cx,
                move |app| app.pacer.column = Some(column),
            ));
        }

        let mut body = col().gap_2().child(limits)
            .child(caption(lang.text("Also sets the reference for Analysis and Compare. Changes the simulation and the next local timer test."), pal))
            .child(policies)
            .child(workloads);
        if self.column.is_some() {
            let first = self.first + 1;
            let last = rows.max(1);
            body = body.child(
                control_row(lang.text("First row"), pal)
                    .child(commit_field(
                        "pace-first-row",
                        first.to_string(),
                        lang.text("First row"),
                        98.,
                        cx,
                        move |app, text| {
                            if let Some(row) = app.typed_whole(&text, 1..=last as u64) {
                                app.pacer.first = row as usize - 1;
                            }
                        },
                    ))
                    .child(
                        slider(
                            "pace-start-row",
                            first as f64,
                            1.,
                            last as f64,
                            1.,
                            cx,
                            |app, row| app.pacer.first = row as usize - 1,
                        )
                        .named(lang.text("First row")),
                    )
                    .child(caption(
                        lang.message(
                            "of {}   ·   Up to {} consecutive samples",
                            [rows.to_string(), COLUMNS.to_string()],
                        ),
                        pal,
                    )),
            );
        }
        body
    }
}

impl Desktop {
    fn start_timer_test(&mut self, cx: &mut Context<Self>) {
        if self.live.busy() || self.pacer.timer_active() {
            return;
        }
        if let Err(error) = self.pacer.timer.start(self.prefs.target, self.pacer.policy) {
            self.pacer.timer.last = Some(Err(error));
            return;
        }
        // Keep the worker off the UI thread and wake the view on completion,
        // even if the user navigated away or a shortcut collected the result.
        cx.spawn(async move |desktop, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let active = cx.try_update(|cx| {
                    desktop.update(cx, |app, cx| {
                        let pending = app.pacer.timer_active();
                        if !pending {
                            cx.notify();
                        }
                        pending
                    })
                });
                if !matches!(
                    active,
                    Ok(Ok(true)) | Err(gpui::AppAccessError::Borrowed { .. })
                ) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn pacer_page(&mut self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let pal = colors(cx);
        let fps = self.prefs.target;
        let rows = self.selected().data.runs[self.current.run].frames.len();
        self.pacer.sync_selection(self.current, rows);
        let busy = self.pacer.timer_active() || self.live.busy();
        let mut setup = card(pal)
            .child(
                row()
                    .flex_wrap()
                    .child(heading(lang.text("Pacing setup"), pal))
                    .child(label(lang.text("Simulation"), 13., pal.blue))
                    .child(caption(
                        lang.text("Experiment here without changing a running game."),
                        pal,
                    )),
            )
            .child(self.pacer.controls(rows, fps, lang, cx));
        if self.pacer.column.is_some() || self.pacer.check_open {
            setup = setup.child(self.run_select(cx));
        }
        setup = setup.child(row().child(fold(
            "pace-guide",
            lang.text("In-game FPS limits"),
            self.pacer.guide_open,
            cx,
            |app| app.pacer.guide_open = !app.pacer.guide_open,
        )));
        if self.pacer.guide_open {
            setup = setup.child(game::guide(lang, pal));
        }
        setup = setup.child(row().child(fold(
            "pace-launch",
            lang.text("Game frame limit at launch"),
            self.pacer.game.open,
            cx,
            |app| app.pacer.game.toggle(),
        )));
        if self.pacer.game.open {
            setup = setup.child(self.pacer.game.draw(fps, busy, lang, cx));
        }
        setup = setup.child(row().child(fold(
            "pace-check",
            lang.text("Check a recorded frame limit"),
            self.pacer.check_open,
            cx,
            |app| app.pacer.check_open = !app.pacer.check_open,
        )));
        if self.pacer.check_open {
            setup = setup.child(check::draw(self, cx));
        }

        let mut page = col().w_full().child(setup);
        let run = &self.selected().data.runs[self.current.run];
        match self.pacer.trial(run, fps) {
            Ok(trial) => {
                let first = if self.pacer.column.is_some() {
                    self.pacer.first
                } else {
                    0
                };
                page = page.child(simulation(trial, first, lang, cx));
            }
            Err(error) => page = page.child(label(error.to_string(), 13., pal.gold)),
        }

        let mut timer = self
            .pacer
            .timer
            .draw(self.live.busy(), lang, cx)
            .child(row().child(fold(
                "pace-sdk",
                lang.text("Using a limiter in an application"),
                self.pacer.sdk_open,
                cx,
                |app| app.pacer.sdk_open = !app.pacer.sdk_open,
            )));
        if self.pacer.sdk_open {
            let command = format!(
                "rustcapx-cli pace --fps {fps:.4} --policy {} --probe {} --json",
                self.pacer.policy.label().to_lowercase(),
                (fps * 2.).round() as usize
            );
            timer = timer
                .child(caption(lang.text("A host app can wait once before each Present via the SDK. Vulkan apps can opt in to the explicit layer. Use one limiter at a time. RustCapX never attaches one to another process."), pal))
                .child(caption(lang.text("To repeat this CPU timer test in a terminal"), pal))
                .child(row().flex_wrap()
                    .child(copy_button("pace-copy-command", lang.text("Copy command"), command.clone(), cx))
                    .child(label(command, 13., pal.text).font_family("Consolas")));
        }
        page.child(timer)
    }

    fn compare_simulation(&mut self, data: crate::model::Session) {
        self.pacer.selection = Some(self.current);
        self.insert(data, None, true, true);
        self.pacer.comparing = true;
        self.show_budgets();
    }
}

fn simulation(trial: Trial, first: usize, lang: Language, cx: &mut Context<Desktop>) -> Div {
    let pal = colors(cx);
    let s = &trial.summary;
    let mut header = row()
        .flex_wrap()
        .child(heading(lang.text("Frame intervals"), pal))
        .child(caption(
            lang.message("{} samples", [s.samples.to_string()]),
            pal,
        ));
    for (title, color) in [
        ("Work", pal.muted),
        ("Wait", pal.accent),
        ("Late frame", pal.gold),
    ] {
        header = header.child(
            row()
                .gap_1()
                .child(div().size(px(9.)).rounded(px(2.)).bg(color))
                .child(caption(lang.text(title), pal)),
        );
    }
    header = header.child(label(
        lang.message("{} ms budget", [format!("{:.3}", s.budget_ms)]),
        13.,
        pal.text,
    ));
    let mut body = card(pal)
        .child(metrics(s, lang, pal))
        .child(header)
        .child(chart::frames(trial.frames, s, first))
        .child(spacing(s, lang, pal))
        .child(row().flex_wrap()
            .child(button("pace-compare", lang.text("Open comparison"), false, true, cx, |app| {
                let run = &app.selected().data.runs[app.current.run];
                match app.pacer.trial(run, app.prefs.target) {
                    Ok(trial) => app.compare_simulation(trial.comparison()),
                    Err(error) => app.fail(error),
                }
            }).help(lang.text("Open two new synthetic runs for analysis. Source data stays unchanged.")))
            .child(caption(lang.text("Creates two synthetic runs. Assumes serial work and ideal waits. Display and input latency are unknown."), pal)));
    for warning in &s.warnings {
        body = body.child(label(warning, 13., pal.gold));
    }
    body
}

fn spacing(s: &Summary, lang: Language, pal: Palette) -> Div {
    caption(
        lang.message(
            "Shortest {} ms   ·   {} of {} intervals shorter than the {} ms target by more than {} µs",
            [format!("{:.4}", s.min_interval_ms),
            s.short_intervals.to_string(),
            s.samples.to_string(),
            format!("{:.4}", s.budget_ms),
            format!("{:.0}", s.spacing_tolerance_ms * 1000.)]
        ),
        pal,
    )
}

fn metrics(s: &Summary, lang: Language, pal: Palette) -> Div {
    let mut line = row().flex_wrap();
    for (title, value, unit, detail) in [
        (
            "Effective rate",
            s.effective_fps,
            "FPS",
            "Count divided by the total simulated time.",
        ),
        (
            "Mean wait",
            s.mean_wait_ms,
            "ms",
            "Average time the limiter would spend waiting per frame.",
        ),
        (
            "P99 interval",
            s.p99_interval_ms,
            "ms",
            "Nearest-rank 99th percentile of the simulated release intervals.",
        ),
        (
            "Worst miss",
            s.peak_late_ms,
            "ms",
            "Largest delay beyond a scheduled deadline.",
        ),
    ] {
        let title = lang.text(title);
        line = line.child(
            col()
                .gap_1()
                .flex_1()
                .min_w(px(138.))
                .p_3()
                .rounded(px(10.))
                .bg(pal.tile)
                .reads(Role::Group, format!("{title} {value:.2} {unit}"))
                .help(lang.text(detail))
                .child(caption(title, pal))
                .child(heading(format!("{value:.2} {unit}"), pal)),
        );
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measurement(rate: f64, complete: bool) -> Measurement {
        let sample = PaceSample {
            interval_ms: 10.125,
            wait_ms: 9.,
            late_ms: 0.125,
            skipped_slots: 0,
        };
        let mut s =
            Summary::compute(rate, Policy::Strict, [(10.125, 9., 0.125, 0)].into_iter()).unwrap();
        s.complete = complete;
        (s, Arc::from([sample]))
    }

    #[gpui::test]
    fn building_the_native_page_keeps_measurements_and_sessions_inert(
        cx: &mut gpui::TestAppContext,
    ) {
        let desktop = cx.new(|_| Desktop::default());
        desktop.update(cx, |app, cx| {
            begin_frame(Palette::new(app.prefs.appearance), cx);
            app.select_page(crate::desktop::Page::Pacer);
            let original = app.current;
            app.pacer.timer.last = Some(Ok(measurement(100., true)));
            app.pacer.game.toggle();
            app.pacer.guide_open = true;
            app.pacer.check_open = true;
            app.pacer.sdk_open = true;
            app.set_reference_fps(60000. / 1001.).unwrap();
            for lang in Language::ALL {
                app.prefs.language = lang;
                for column in [None, Some(Work::Gpu), Some(Work::Cpu), Some(Work::Present)] {
                    app.pacer.column = column;
                    let _ = app.pacer_page(cx);
                }
            }
            assert_eq!(app.current, original);
            assert_eq!(app.prefs.target, 60000. / 1001.);
            assert_eq!(
                app.pacer
                    .timer
                    .last
                    .as_ref()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .0
                    .target_fps,
                100.
            );
            assert!(!app.live.busy() && !app.pacer.timer_active());
            assert!(app.pacer.check.is_none() && app.pacer.timer.pinned.is_none());
        });
    }

    #[test]
    fn timer_poll_is_nonblocking_and_keeps_the_last_complete_reference() {
        let mut lab = Lab::default();
        lab.timer.last = Some(Ok(measurement(100., true)));
        lab.timer.pin();
        let (tx, rx) = mpsc::sync_channel(1);
        lab.timer.pending = Some(rx);
        assert!(lab.timer_active());
        tx.send(Ok(measurement(144., false))).unwrap();
        assert!(!lab.timer_active());
        lab.timer.pin();
        assert_eq!(lab.timer.pinned.as_ref().unwrap().target_fps, 100.);
        let (tx, rx) = mpsc::sync_channel(1);
        lab.timer.pending = Some(rx);
        drop(tx);
        assert!(!lab.timer_active());
        assert!(matches!(lab.timer.last, Some(Err(_))));
        assert_eq!(lab.timer.pinned.as_ref().unwrap().target_fps, 100.);
    }

    #[test]
    fn row_follows_the_selected_run_and_clamps_when_it_is_shortened() {
        let mut lab = Lab {
            column: Some(Work::Cpu),
            ..Lab::default()
        };
        let selected = Selection { record: 1, run: 0 };
        lab.sync_selection(selected, 100);
        lab.first = 40;
        lab.sync_selection(selected, 100);
        assert_eq!(lab.first, 40);
        lab.sync_selection(selected, 9);
        assert_eq!(lab.first, 8);
        lab.sync_selection(Selection { run: 1, ..selected }, 100);
        assert_eq!(lab.first, 0);
    }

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
