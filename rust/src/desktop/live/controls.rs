//! Native capture controls. Only explicit user actions change preferences or arm a trace.
use super::{
    Desktop, Live, MAX_MONITOR_S, Plan, Source, overlay, platform, plots, readout, timer_label,
};
use crate::desktop::{input::commit_field, library::library_tip, ui::*};
use gpui::{ClipboardItem, ClipboardKind, Context, Div, div, prelude::*, relative};
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
enum Timer {
    Capture,
    Example,
    Monitor,
    Delay,
}

impl Timer {
    fn id(self) -> &'static str {
        match self {
            Self::Capture => "record-duration",
            Self::Example => "example-duration",
            Self::Monitor => "monitor-duration",
            Self::Delay => "record-delay",
        }
    }

    fn range(self) -> std::ops::RangeInclusive<u64> {
        match self {
            Self::Capture => 1..=3600,
            Self::Example => 1..=60,
            Self::Monitor => 1..=MAX_MONITOR_S,
            Self::Delay => 0..=60,
        }
    }

    fn set(self, app: &mut Desktop, seconds: u64) {
        if app.live.busy() || !self.range().contains(&seconds) {
            return;
        }
        match self {
            Self::Capture | Self::Example => app.prefs.duration_s = seconds,
            Self::Monitor => app.live.monitor_duration_s = Some(seconds),
            Self::Delay => app.prefs.delay_s = seconds,
        }
    }

    fn control(self, app: &Desktop, cx: &mut Context<Desktop>) -> Div {
        let lang = app.prefs.language;
        let p = colors(cx);
        let (title, presets): (_, &[u64]) = match self {
            Self::Monitor => ("Monitor for", &[300, 1800, 3600, MAX_MONITOR_S]),
            Self::Delay => ("Start delay", &[0, 3, 5, 10]),
            Self::Capture | Self::Example => ("Duration", &[15, 30, 60, 120]),
        };
        let value = match self {
            Self::Delay => app.prefs.delay_s,
            _ => app.live.duration_seconds(&app.prefs),
        };
        let mut line = row()
            .flex_wrap()
            .gap(px(6.))
            .child(label(lang.text(title), 13., p.text).min_w(px(82.)))
            .child(commit_field(
                self.id(),
                value.to_string(),
                (lang.text(title), lang.text("Seconds")),
                78.,
                cx,
                move |app, text| {
                    if let Ok(n) = text.trim().parse()
                        && self.range().contains(&n)
                    {
                        self.set(app, n);
                    } else {
                        let range = self.range();
                        app.inform(app.prefs.language.message(
                            "Enter whole seconds from {} to {}.",
                            [range.start().to_string(), range.end().to_string()],
                        ));
                    }
                },
            ))
            .child(label("s", 12., p.muted));
        for &t in presets.iter().filter(|t| self.range().contains(t)) {
            line = line.child(
                choice(
                    (self.id(), t as usize),
                    timer_label(t),
                    value == t,
                    true,
                    cx,
                    move |app| self.set(app, t),
                )
                .px(px(8.))
                .text_size(px(13.)),
            );
        }
        line
    }
}

impl Live {
    fn frozen_plan(&self) -> Option<&Plan> {
        self.active
            .as_ref()
            .map(|r| &r.plan)
            .or_else(|| self.countdown.as_ref().map(|(_, plan)| plan))
    }

    pub(in crate::desktop) fn use_rustburner(&mut self, enabled: bool) {
        self.rustburner = enabled;
        if enabled {
            self.sensors = false;
            self.hwinfo = false;
        }
    }

    fn select_gpu_feed(&mut self, feed: overlay::GpuFeed) {
        if self.gpu_feed == feed {
            return;
        }
        self.gpu_feed = feed;
        if let Some(active) = &mut self.active {
            active.hud_state.get_or_insert_default().forget_gpu();
            active.last_preview = None;
        }
        if let Some(playback) = &mut self.playback {
            playback.set_gpu_feed(feed);
            playback.tick(Instant::now(), &mut self.readout);
        }
    }
}

impl Desktop {
    pub(in crate::desktop) fn rustburner_choice(&mut self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let idle = !self.live.busy();
        let mut controls = col()
            .child(toggle("capture-rustburner", lang.text("Read RustBurner"), self.live.rustburner, idle, cx,
                |app, enabled| app.live.use_rustburner(enabled)))
            .child(label(lang.text("Reuse CPU, RAM and GPU readings. Replaces the hardware and HWiNFO readers for this session."), 12., p.muted));
        if self.live.rustburner {
            let current = self.live.rustburner_gpu.to_string();
            let field = if idle {
                div().child(commit_field(
                    "capture-rustburner-gpu",
                    current,
                    (lang.text("RustBurner GPU"), "0–31"),
                    72.,
                    cx,
                    |app, text| {
                        if let Ok(index @ 0..=31) = text.trim().parse::<u32>() {
                            app.live.rustburner_gpu = index;
                        } else {
                            app.inform(
                                app.prefs
                                    .language
                                    .text("Enter a RustBurner GPU index from 0 to 31."),
                            );
                        }
                    },
                ))
            } else {
                label(current, 13., p.muted)
            };
            controls = controls
                .child(
                    row()
                        .child(label(lang.text("RustBurner GPU"), 13., p.text))
                        .child(field),
                )
                .child(label(
                    lang.text("In RustBurner, enable sharing under Settings → Integrations."),
                    12.,
                    p.muted,
                ));
        }
        controls
    }

    fn overlay_toggle(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        if self.opaque {
            return label(
                lang.text(
                    "The external overlay is unavailable in opaque mode. The editor still works.",
                ),
                12.,
                p.muted,
            );
        }
        let controls = col()
            .child(toggle("external-overlay", lang.text("External overlay"), self.live.hud, true, cx, |app, enabled| {
                app.live.hud = enabled;
                if !enabled { app.live.stop_game_monitor(); }
            }))
            .child(label(lang.text("A separate, click-through window for capture, monitoring or replay. Exclusive fullscreen may hide it."), 12., p.muted));
        #[cfg(windows)]
        if self.live.hud
            && !self.live.replaying()
            && (self.live.monitoring() || self.prefs.source != Source::Replay)
        {
            return controls.child(toggle(
                "follow-display",
                lang.text("Follow a borderless game across displays"),
                self.live.follow_display,
                true,
                cx,
                |app, value| app.live.follow_game(value),
            ));
        }
        controls
    }

    pub(super) fn console_picker(&self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let value = self
            .prefs
            .presentmon
            .as_deref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| lang.text("Console executable").to_string());
        row()
            .flex_wrap()
            .child(button_with_context(
                "capture-select-console",
                lang.text("Choose file"),
                false,
                !self.live.busy(),
                cx,
                Self::choose_exe,
            ))
            .child(
                label(&value, 12., p.muted)
                    .id("capture-console-path")
                    .min_w(px(0.))
                    .flex_1()
                    .truncate()
                    .tooltip(library_tip(value, p)),
            )
    }

    fn target_selector(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let line =
            row()
                .flex_wrap()
                .child(label(lang.text("Process ID"), 13., p.text).min_w(px(82.)))
                .child(
                    input(
                        "capture-pid",
                        self.live.pid.clone(),
                        "PID",
                        cx,
                        |app, pid| app.live.pid = pid,
                    )
                    .w(px(116.))
                    .flex_none(),
                )
                .child(button(
                    "capture-find-windows",
                    lang.text("Find windows"),
                    false,
                    true,
                    cx,
                    |app| match platform::targets() {
                        Ok(targets) => {
                            if targets.is_empty() {
                                app.inform(app.prefs.language.text(
                                    "No application windows found. You can enter a process ID.",
                                ));
                            }
                            app.live.targets = targets;
                        }
                        Err(error) => app.fail(error),
                    },
                ));
        let mut controls = col().child(line);
        if self.live.targets.is_empty() {
            return controls;
        }
        controls = controls.child(
            row()
                .flex_wrap()
                .child(
                    input(
                        "capture-window-filter",
                        self.live.filter.clone(),
                        lang.text("Filter windows"),
                        cx,
                        |app, value| app.live.filter = value,
                    )
                    .flex_1(),
                )
                .child(button(
                    "capture-clear-windows",
                    lang.text("Clear list"),
                    false,
                    true,
                    cx,
                    |app| {
                        app.live.targets.clear();
                        app.live.filter.clear();
                    },
                )),
        );
        let term = self.live.filter.trim().to_lowercase();
        let mut list = crate::desktop::list::column("capture-windows", 158.);
        let mut found = false;
        for (index, target) in self.live.targets.iter().enumerate() {
            let name = format!(
                "{}   ·   {}   ·   {}",
                target.pid, target.name, target.title
            );
            if !term.is_empty() && !name.to_lowercase().contains(&term) {
                continue;
            }
            found = true;
            let pid = target.pid;
            list = list.child(
                choice(
                    ("capture-window", index),
                    &name,
                    self.live.pid == pid.to_string(),
                    true,
                    cx,
                    move |app| app.live.pid = pid.to_string(),
                )
                .w_full()
                .tooltip(library_tip(name, p))
                .justify_start()
                .min_w(px(0.))
                .overflow_hidden()
                .flex_none(),
            );
        }
        if found {
            controls.child(list)
        } else {
            controls.child(label(lang.text("No matching windows."), 12., p.muted))
        }
    }

    fn capture_setup(&mut self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let mut sources = row().flex_wrap();
        for (index, mode) in [Source::Native, Source::PresentMon, Source::Replay]
            .into_iter()
            .enumerate()
        {
            sources = sources.child(choice(
                ("capture-source", index),
                lang.text(mode.name()),
                mode == self.prefs.source,
                true,
                cx,
                move |app| {
                    app.prefs.source = mode;
                    #[cfg(windows)]
                    if mode != Source::Native {
                        app.live.disarm_detection();
                    }
                },
            ));
        }
        let mut controls = col()
            .child(heading(lang.text("Frame source"), p))
            .child(sources);
        controls = match self.prefs.source {
            Source::Native => controls.child(label(lang.text("DXGI and Direct3D 9 Present calls. Requires Windows trace access. For display timing, try a compatible PresentMon console."), 12., p.muted)),
            Source::PresentMon => controls
                .child(label(lang.text("Choose a trusted PresentMon console. It runs when you start a capture and needs Windows trace access."), 12., p.muted))
                .child(self.console_picker(cx))
                .child(toggle("capture-pc-latency", lang.text("Request instrumented PC latency when available"), self.prefs.pc_latency, true, cx, |app, value| app.prefs.pc_latency = value)),
            Source::Replay => controls.child(label(lang.text("Practice with a synthetic trace for up to 60 seconds. No target, sensor readings or output files."), 12., p.muted)),
        };
        if self.prefs.source != Source::Replay {
            controls = controls.child(self.target_selector(cx)).child(
                row()
                    .flex_wrap()
                    .child(label(lang.text("Mode"), 13., p.text).min_w(px(82.)))
                    .child(choice(
                        "capture-record",
                        lang.text("Record"),
                        !self.live.monitor_only,
                        true,
                        cx,
                        |app| {
                            app.live.monitor_only = false;
                            #[cfg(windows)]
                            app.live.disarm_detection();
                        },
                    ))
                    .child(choice(
                        "capture-monitor",
                        lang.text("Monitor only"),
                        self.live.monitor_only,
                        true,
                        cx,
                        |app| app.live.monitor_only = true,
                    ))
                    .child(label(
                        lang.text(if self.live.monitor_only {
                            "Discard readings on stop."
                        } else {
                            "Save after capture."
                        }),
                        12.,
                        p.muted,
                    )),
            );
        }
        #[cfg(windows)]
        if self.prefs.source == Source::Native && self.live.monitor_only {
            controls = controls
                .child(self.automatic_control(cx))
                .child(self.monitor_retry_control(cx));
        }
        let timer = match self.prefs.source {
            Source::Replay => Timer::Example,
            _ if self.live.monitor_only => Timer::Monitor,
            _ => Timer::Capture,
        };
        controls
            .child(timer.control(self, cx))
            .child(Timer::Delay.control(self, cx))
    }

    pub(in crate::desktop) fn capture_action_label(&self) -> &'static str {
        let lang = self.prefs.language;
        if self.live.busy() {
            return lang.text(if self.live.handoff.is_some() {
                "Cancel recording"
            } else if self.live.repeat.is_some() {
                "Stop series"
            } else if self.live.countdown.is_some() {
                "Cancel countdown"
            } else if self.live.replaying() {
                "Stop replay"
            } else if self.live.monitoring() {
                "Stop monitoring"
            } else {
                "Stop capture"
            });
        }
        let replay = self.prefs.source == Source::Replay;
        if (replay || !self.live.monitor_only) && self.series.repetitions().is_some() {
            lang.text(if replay {
                "Start replay series"
            } else {
                "Start series"
            })
        } else if replay {
            lang.text("Start replay")
        } else if self.live.monitor_only {
            lang.text("Start monitoring")
        } else {
            lang.text("Start capture")
        }
    }

    fn capture_source(&mut self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let busy = self.live.busy();
        let replay = self.prefs.source == Source::Replay;
        let mut panel = card(p);
        if busy {
            let mut status = row().flex_wrap().child(label(
                self.live.status_in(lang),
                15.,
                if self.live.replaying() { p.blue } else { p.red },
            ));
            if let Some(plan) = self.live.frozen_plan() {
                if plan.source != Source::Replay {
                    status = status.child(label(format!("PID {}", plan.pid), 13., p.muted));
                }
                status = status.child(label(
                    lang.message("{} planned", [timer_label(plan.duration.as_secs())]),
                    13.,
                    p.muted,
                ));
                if plan.monitor_only {
                    status = status.child(label(lang.text("Monitor only"), 13., p.accent));
                    #[cfg(windows)]
                    if self.live.watch.is_some() {
                        status = status.child(label(
                            lang.text("Auto · Stop disables auto-monitoring"),
                            12.,
                            p.muted,
                        ));
                    }
                }
            }
            panel = panel.child(status);
        } else {
            panel = panel.child(self.capture_setup(cx));
        }
        let needs_input = if busy {
            None
        } else {
            self.live.target_pid(&self.prefs).err()
        };
        let mut actions = row().flex_wrap().child(
            button(
                "capture-action",
                self.capture_action_label(),
                !busy,
                needs_input.is_none(),
                cx,
                |app| app.toggle_capture(),
            )
            .when(busy, |stop| stop.text_color(p.red)),
        );
        if !busy
            && (replay || !self.live.monitor_only)
            && let Some(runs) = self.series.repetitions()
        {
            let left = runs.total - runs.completed;
            let hint = if left == 1 {
                lang.text("Final run").to_owned()
            } else {
                lang.message(
                    "{} runs left · {} s pause",
                    [left.to_string(), runs.pause.as_secs().to_string()],
                )
            };
            actions = actions.child(label(hint, 12., p.muted));
        }
        if self.live.can_record_monitor() {
            actions = actions.child(button(
                "capture-monitor-record",
                lang.text(if self.series.repetitions().is_some() {
                    "Start series"
                } else {
                    "Start recording"
                }),
                true,
                true,
                cx,
                Self::record_monitor,
            ));
        }
        if self.hotkeys.is_some() {
            actions = actions.child(label(
                self.prefs.shortcuts.capture.to_string(),
                12.,
                p.muted,
            ));
        }
        panel = panel.child(actions);
        if let Some(hint) = needs_input {
            panel = panel.child(label(lang.text(hint), 12., p.muted));
        }
        if self.live.can_record_monitor() {
            panel = panel.child(label(lang.text("Discard the monitoring preview, then record the same PID using the recording timer and start delay."), 12., p.muted));
            if self.hotkeys.is_some() {
                panel = panel.child(toggle("record-from-monitor", lang.message(
                    "Use the capture shortcut to record this PID for {} instead of stopping monitoring",
                    [timer_label(self.prefs.duration_s.clamp(1, 3600))],
                ), self.live.record_from_monitor, true, cx, |app, value| app.live.record_from_monitor = value));
            }
        }
        if !replay
            && self.live.monitor_only
            && self
                .live
                .active
                .as_ref()
                .map_or(self.live.obs_enabled, |r| r.plan.obs)
        {
            panel = panel.child(label(
                lang.text("OBS text output remains enabled."),
                12.,
                p.gold,
            ));
        }
        if self.hotkeys.is_some() && !busy && self.prefs.auto_target && !replay {
            panel = panel.child(label(lang.text("The shortcut targets the foreground window. The Start button uses the selected PID."), 12., p.muted));
        }
        panel
    }

    fn capture_options(&mut self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        // The shortcut can start a native trace while the form still says Replay.
        let replay = self
            .live
            .frozen_plan()
            .map_or(self.prefs.source, |plan| plan.source)
            == Source::Replay;
        let monitor = self
            .live
            .frozen_plan()
            .map_or(self.live.monitor_only, |plan| plan.monitor_only);
        let idle = !self.live.busy();
        let title = if replay {
            "Replay options"
        } else if monitor {
            "Monitoring options"
        } else {
            "Recording options"
        };
        let mut panel = card(p)
            .child(heading(lang.text(title), p))
            .child(label(
                lang.text("These switches reset when RustCapX closes."),
                12.,
                p.muted,
            ))
            .child(self.overlay_toggle(cx));
        if replay {
            return panel;
        }
        if self.live.hud {
            if !self
                .live
                .frozen_plan()
                .map_or(monitor || self.prefs.show_hud_recording, Plan::permits_hud)
            {
                panel = panel.child(label(lang.text("The overlay pauses during recordings. Enable it in Settings to keep it visible."), 12., p.gold));
            } else if self
                .live
                .active
                .as_ref()
                .is_some_and(|r| r.fullscreen_corner.is_some())
            {
                panel = panel.child(label(lang.text("The window fills its display. If the HUD is hidden, try borderless or windowed mode."), 12., p.muted));
            }
        }
        panel = panel
            .child(toggle(
                "capture-sensors",
                lang.text("Read hardware sensors"),
                self.live.sensors,
                idle,
                cx,
                |app, enabled| {
                    app.live.sensors = enabled;
                    if enabled {
                        app.live.use_rustburner(false);
                    }
                },
            ))
            .child(label(
                lang.text("Include available CPU, memory and GPU data."),
                12.,
                p.muted,
            ))
            .child(toggle(
                "capture-hwinfo",
                lang.text("Read HWiNFO"),
                self.live.hwinfo,
                idle,
                cx,
                |app, enabled| {
                    app.live.hwinfo = enabled;
                    if enabled {
                        app.live.use_rustburner(false);
                    }
                },
            ))
            .child(label(
                lang.text("Requires shared memory enabled in HWiNFO."),
                12.,
                p.muted,
            ))
            .child(self.rustburner_choice(cx))
            .child(toggle(
                "capture-logical-cpu",
                lang.text("Logical CPU loads"),
                self.live.logical_cpu,
                idle,
                cx,
                |app, enabled| app.live.logical_cpu = enabled,
            ))
            .child(label(
                lang.text("Up to 128 processors at one-second intervals or slower."),
                12.,
                p.muted,
            ))
            .child(toggle(
                "capture-obs",
                lang.text("OBS text output"),
                self.live.obs_enabled,
                idle,
                cx,
                |app, enabled| app.live.obs_enabled = enabled,
            ))
            .child(label(
                lang.text("Write to a local folder outside cloud sync."),
                12.,
                p.muted,
            ))
            .child(
                row()
                    .flex_wrap()
                    .child(label(lang.text("Recordings folder"), 13., p.text))
                    .child(button_with_context(
                        "capture-folder",
                        lang.text("Change folder"),
                        false,
                        idle,
                        cx,
                        Self::choose_folder,
                    )),
            )
            .child(
                label(self.prefs.recordings.display().to_string(), 12., p.muted)
                    .id("capture-recordings-path")
                    .w_full()
                    .truncate()
                    .tooltip(library_tip(self.prefs.recordings.display().to_string(), p)),
            );
        if self.live.obs_enabled
            && let Some(feed) = self
                .live
                .active
                .as_ref()
                .and_then(|r| r.feed.as_ref())
                .or(self.live.idle_feed.as_ref())
        {
            let path = feed.path().to_string_lossy().into_owned();
            panel = panel
                .child(
                    row()
                        .flex_wrap()
                        .child(label(lang.text("OBS file"), 13., p.text))
                        .child(button_with_context(
                            "capture-copy-obs",
                            lang.text("Copy path"),
                            false,
                            true,
                            cx,
                            {
                                let path = path.clone();
                                move |_, cx| {
                                    cx.write_clipboard(
                                        ClipboardKind::Standard,
                                        ClipboardItem::new_string(path.clone()),
                                    );
                                }
                            },
                        )),
                )
                .child(
                    label(&path, 12., p.muted)
                        .id("capture-obs-path")
                        .w_full()
                        .truncate()
                        .tooltip(library_tip(path, p)),
                );
        }
        panel
    }

    fn live_preview(&self, p: Palette) -> Div {
        let lang = self.prefs.language;
        let v = &self.live.readout;
        let p1 = if v.stats_timing == crate::model::Timing::Display {
            "Display P1"
        } else {
            "Present P1"
        };
        let mut metrics = row().w_full().flex_wrap();
        for (name, value, unit) in [
            ("Present FPS", v.fps, "fps"),
            (p1, v.p1, "fps"),
            ("GPU power", v.gpu_w, "W"),
            ("Elapsed", Some(v.elapsed_s), "s"),
        ] {
            let text = value
                .filter(|v| v.is_finite())
                .map_or_else(|| "—".to_owned(), |v| format!("{v:.1}"));
            metrics = metrics.child(
                col()
                    .flex_1()
                    .min_w(px(112.))
                    .bg(p.tile)
                    .rounded(px(8.))
                    .p(px(12.))
                    .child(label(lang.text(name), 12., p.muted))
                    .child(
                        row()
                            .child(label(text, 22., p.text))
                            .child(label(unit, 12., p.muted)),
                    ),
            );
        }
        let mut panel = card(p)
            .child(metrics)
            .child(heading(lang.text("Recent Present intervals"), p));
        panel = if self.live.active.as_ref().is_some_and(|r| {
            r.plan.source == Source::PresentMon && r.recorded_s.is_none() && !r.stopping
        }) {
            panel.child(label(lang.text("Waiting for PresentMon. The first batch can take several seconds. Stopping now may leave no frames to save."), 13., p.gold))
        } else if v.intervals_ms.is_empty() {
            panel.child(label(lang.text("Waiting for frame events…"), 13., p.muted))
        } else {
            let mut t = 0.;
            let points = v
                .intervals_ms
                .iter()
                .map(|&ms| {
                    t += ms / 1000.;
                    (t, ms)
                })
                .collect::<Vec<_>>();
            panel.child(plots::timeline(points, "ms", p.accent, 155.))
        };
        if let Some(record) = &self.live.active {
            let progress =
                record.recorded_s.unwrap_or_default() as f32 / record.plan.duration.as_secs_f32();
            panel = panel.child(
                div()
                    .w_full()
                    .h(px(5.))
                    .bg(p.tile)
                    .rounded_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(progress.clamp(0., 1.)))
                            .bg(p.accent),
                    ),
            );
            for warning in &record.warnings {
                panel = panel.child(label(warning, 13., p.gold));
            }
            if let Some(readings) = &record.recorder {
                for warning in readings.status() {
                    panel = panel.child(label(warning, 13., p.gold));
                }
            }
        }
        panel
    }

    pub(in crate::desktop) fn capture_page(&mut self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let mut content = col().w_full();
        #[cfg(windows)]
        {
            content = content.child(self.media_controls(cx));
        }
        if self.live.busy() {
            content = content.child(self.live_preview(p));
        }
        if self.live.playback.is_some() {
            return content.child(
                card(p)
                    .child(self.playback_controls(cx))
                    .child(self.overlay_toggle(cx)),
            );
        }
        if self.live.busy() {
            content = content
                .child(self.capture_source(cx))
                .child(self.capture_options(cx));
        } else {
            let setup = col()
                .min_w(px(0.))
                .flex_basis(px(428.))
                .flex_grow(1.)
                .child(self.capture_source(cx))
                .child(card(p).child(self.playback_controls(cx)));
            let options = self
                .capture_options(cx)
                .min_w(px(0.))
                .flex_basis(px(384.))
                .flex_grow(1.);
            content = content.child(
                row()
                    .w_full()
                    .items_start()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(setup)
                    .child(options),
            );
        }
        let monitoring = self.live.frozen_plan().map_or(
            self.prefs.source != Source::Replay && self.live.monitor_only,
            |plan| plan.monitor_only,
        );
        content.child(self.series_panel(cx, monitoring))
    }

    /// Save what the editor shows. During a review that is the imported layout with its
    /// edits, which has to become the layout of this session as well.
    fn save_shown_layout(&mut self) {
        self.apply_design();
        match self.profile.save_layout(&self.prefs.layout) {
            Ok(()) => {
                self.inform(self.prefs.language.text(
                    "Layout saved. Imported tile designs and the overlay switch reset on exit.",
                ))
            }
            Err(error) => self.fail(error),
        }
    }

    pub(in crate::desktop) fn overlay_page(&mut self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let mut controls = card(p);
        #[cfg(windows)]
        if !self.opaque {
            controls = controls.child(self.game_key_control(cx));
            if !self.live.busy() {
                controls = controls.child(self.monitor_retry_control(cx));
            }
        }
        controls = controls.child(self.overlay_toggle(cx));
        let mode = if self.live.replaying() {
            "Replay"
        } else if self.live.recording() {
            "Live preview"
        } else {
            "Record preview"
        };
        let mut feeds = row()
            .flex_wrap()
            .child(label(lang.text("GPU source"), 13., p.text));
        for (index, feed) in overlay::GpuFeed::ALL.into_iter().enumerate() {
            feeds = feeds.child(choice(
                ("overlay-gpu", index),
                feed.label(),
                self.live.gpu_feed == feed,
                true,
                cx,
                move |app| app.live.select_gpu_feed(feed),
            ));
        }
        let mut actions = row()
            .flex_wrap()
            .child(label(lang.text(mode), 13., p.accent));
        if !self.opaque && !self.live.busy() {
            actions = actions.child(button(
                "overlay-setup",
                lang.text("Set up game HUD"),
                false,
                true,
                cx,
                Self::setup_game_hud,
            ));
        }
        actions = actions.child(button(
            "overlay-save-layout",
            lang.text("Save layout"),
            true,
            true,
            cx,
            Self::save_shown_layout,
        ));
        let preview = card(p)
            .child(actions)
            .child(feeds)
            .child(label(lang.text("Filter the HUD and OBS readings for this session. A missing feed shows dashes. This never starts a sensor or changes the saved recording."), 12., p.muted))
            .child(self.playback_controls(cx));
        let content = col().w_full().child(
            row()
                .w_full()
                .flex_wrap()
                .items_start()
                .gap(px(12.))
                .child(controls.min_w(px(0.)).flex_basis(px(330.)).flex_grow(1.))
                .child(preview.min_w(px(0.)).flex_basis(px(560.)).flex_grow(1.)),
        );
        let values = if self.live.recording() {
            self.live.readout.clone()
        } else {
            let run = &self.selected().data.runs[self.current.run];
            let end = run.frames.last().map_or(0., |f| f.time_s);
            let mut sensors = crate::desktop::playback::preview_readings(run, end);
            self.live.gpu_feed.filter(&mut sensors);
            let mut preview = readout(Some(run), &sensors, end, false);
            preview.history = self.series.history(None);
            preview
        };
        content.child(self.design_editor(cx, &values))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_edits_are_bounded_and_distinct_during_monitor_and_replay() {
        let mut app = Desktop::default();
        Timer::Capture.set(&mut app, 2400);
        Timer::Delay.set(&mut app, 3);
        Timer::Monitor.set(&mut app, MAX_MONITOR_S);
        Timer::Monitor.set(&mut app, MAX_MONITOR_S + 1);
        Timer::Delay.set(&mut app, 61);
        Timer::Example.set(&mut app, 61);
        assert_eq!(app.prefs.duration_s, 2400);
        assert_eq!(app.prefs.delay_s, 3);
        assert_eq!(app.live.monitor_duration_s, Some(MAX_MONITOR_S));
        app.prefs.source = Source::Replay;
        app.toggle_capture();
        Timer::Example.set(&mut app, 10);
        assert_eq!(app.prefs.duration_s, 2400);
        assert_eq!(app.capture_action_label(), "Cancel countdown");
        app.live.stop();
    }

    #[test]
    fn save_layout_keeps_what_the_editor_shows_during_a_review() {
        use crate::{desktop::settings::Profile, overlay::profile::Design};
        let dir = tempfile::tempdir().unwrap();
        let mut app = Desktop::default();
        app.profile = Profile::portable(&dir.path().join("rustcapx.exe"));
        app.prefs.layout = app.profile.load().unwrap().layout;
        let before = app.prefs.layout.clone();
        let imported = overlay::profile::decode(
            &include_bytes!("../../../../fixtures/synthetic/layouts/rows.json")[..],
        );
        let Ok(Design::Editable(mut imported)) = imported else {
            panic!("an editable layout");
        };
        imported.layout.scale = 1.75; // as an edit during the review leaves it
        let shown = imported.layout.clone();
        assert_ne!(shown, before);
        app.preview_design(Design::Editable(imported));
        assert_eq!(app.prefs.layout, before);
        app.save_shown_layout();
        assert!(app.notice.as_ref().is_some_and(|notice| !notice.error));
        assert_eq!(app.profile.load().unwrap().layout, shown);
        // The session goes on with the same layout, so saving the settings keeps it, too.
        assert_eq!(app.prefs.layout, shown);
        assert!(!app.live.hud && !app.live.busy());
    }

    /// Uses the simulated platform, without a window or a live source.
    #[cfg(debug_assertions)]
    #[test]
    fn a_chosen_mode_never_looks_like_the_button_that_starts_the_capture() {
        use crate::desktop::{Appearance, Page};
        use gpui::{Background, TestAppContext};
        for mode in [Appearance::Dark, Appearance::Light] {
            let mut test = TestAppContext::builder()
                .with_seed(0)
                .with_text_system(
                    gpui_platform_windows::text_system().expect("DirectWrite initialization"),
                )
                .build();
            let (_, mut view) = test.add_window_view(|_, _| {
                let mut app = Desktop::default();
                app.set_appearance(mode);
                app.select_page(Page::Capture);
                app.live.pid = "4711".into();
                app
            });
            view.simulate_resize(gpui::size(px(1300.), px(852.)));
            test.run_until_parked_with_frame();
            let mut fill = |name: &str| -> Background {
                view.update(|window, _| {
                    let scale = window.scale_factor();
                    let at = window.debug_bounds(name).expect(name).center();
                    let near = |a: f32, b: gpui::Pixels| (a - f32::from(b) * scale).abs() < 2.;
                    window
                        .painted_quads()
                        .iter()
                        .find(|quad| {
                            let center = quad.bounds.center();
                            near(center.x.0, at.x) && near(center.y.0, at.y)
                        })
                        .expect(name)
                        .background
                })
            };
            let start = fill("Start capture");
            for (chosen, other) in [
                ("Record", "Monitor only"),
                ("Native Windows", "PresentMon"),
                ("0s", "3s"),
            ] {
                assert_ne!(fill(chosen), start, "{chosen}");
                assert_ne!(fill(chosen), fill(other), "{chosen}");
                assert_ne!(fill(other), start, "{other}");
            }
            test.quit();
        }
    }

    #[test]
    fn capture_instructions_keep_their_values_in_every_language() {
        use crate::desktop::language::Language;
        for source in [
            "Start series",
            "Start replay series",
            "Final run",
            "{} runs left · {} s pause",
            "{} planned",
            "Enter whole seconds from {} to {}.",
            "Enter a RustBurner GPU index from 0 to 31.",
            "No application windows found. You can enter a process ID.",
            "No matching windows.",
            "Auto · Stop disables auto-monitoring",
            "Use the capture shortcut to record this PID for {} instead of stopping monitoring",
            "The window fills its display. If the HUD is hidden, try borderless or windowed mode.",
            "Waiting for PresentMon. The first batch can take several seconds. Stopping now may leave no frames to save.",
            "Filter the HUD and OBS readings for this session. A missing feed shows dashes. This never starts a sensor or changes the saved recording.",
        ] {
            for language in Language::ALL.into_iter().skip(1) {
                let text = language.text(source);
                assert_ne!(text, source, "{language:?}");
                assert_eq!(
                    text.matches("{}").count(),
                    source.matches("{}").count(),
                    "{language:?} {source}"
                );
            }
        }
    }

    #[test]
    fn every_message_in_the_game_is_translated() {
        use crate::desktop::language::Language;
        for source in [
            "Not recording",
            "Recording cancelled",
            "Recording not saved",
            "Monitoring stopped",
            "Series stopped",
            "No frames yet",
            "Nothing was recorded.",
            "No further run starts.",
            "Close the open dialog in RustCapX first.",
            "Recording cancelled while a dialog was open.",
            "Still finishing the previous capture. Start again once it has been saved.",
            "Wait for the two-second timer check to finish before starting a capture.",
            "No frames have arrived since the recording started. If the game was still loading, stop and record again.",
            "Vulkan and OpenGL games need PresentMon.",
        ] {
            for language in Language::ALL.into_iter().skip(1) {
                assert_ne!(language.text(source), source, "{language:?}");
            }
        }
    }

    #[test]
    fn changing_the_display_source_never_enables_sensors() {
        let mut live = Live::default();
        for feed in overlay::GpuFeed::ALL {
            live.select_gpu_feed(feed);
            assert_eq!(live.gpu_feed, feed);
            assert!(!live.rustburner && !live.hwinfo && !live.sensors);
        }
    }
}
