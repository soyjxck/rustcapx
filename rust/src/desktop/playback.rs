//! Replay an open run without arming a live backend or creating a second record.
use super::{Desktop, input::slider, library::library_tip, records::display_name, ui::*};
use crate::{
    model::{SensorTrack, Session, Window},
    overlay::{GpuFeed, Readout},
};
use anyhow::{Context, Result, ensure};
use gpui::{Context as ViewContext, Div, prelude::*};
use std::{sync::Arc, time::Instant};

/// How far an arrow key moves the position, as a part of the replay. Page Up and Page Down
/// move ten times as far.
const KEY_STEP: f64 = 0.01;

/// Absolute time stays on the original clock. The UI presents a zero-based slider.
pub(super) struct Playback {
    session: Arc<Session>,
    run: usize,
    begin: usize,
    window: Window,
    elapsed: f64,
    last_tick: Instant,
    paused: bool,
    repeat: bool,
    speed: f64,
    rendered: Option<f64>,
    gpu_feed: GpuFeed,
    /// Per-track hold time, absent for an unordered track.
    hold: Vec<Option<f64>>,
}

impl Playback {
    pub fn new(session: Arc<Session>, run: usize, selected: Option<Window>) -> Result<Self> {
        let source = session.runs.get(run).context("No run selected")?;
        let frames = &source.frames;
        ensure!(
            frames.iter().all(|f| f.time_s.is_finite())
                && frames.is_sorted_by(|a, b| a.time_s <= b.time_s),
            "Playback requires frames in time order"
        );
        let first = selected.map_or(0, |w| frames.partition_point(|f| f.time_s < w.start_s));
        let after = selected.map_or(frames.len(), |w| {
            frames.partition_point(|f| f.time_s <= w.end_s)
        });
        ensure!(first < after, "No frames in this selection");
        let window = Window {
            start_s: frames[first].time_s,
            end_s: frames[after - 1].time_s,
        };
        let span = window.end_s - window.start_s;
        ensure!(
            span.is_finite() && span > 0.,
            "Select frames at two or more different times for playback"
        );
        let hold = source
            .sensors
            .iter()
            .map(|t| {
                (t.samples.iter().all(|s| s.time_s.is_finite())
                    && t.samples.is_sorted_by(|a, b| a.time_s <= b.time_s))
                .then(|| hold_seconds(t))
            })
            .collect();
        Ok(Self {
            session,
            run,
            begin: first,
            window,
            elapsed: 0.,
            last_tick: Instant::now(),
            paused: false,
            repeat: false,
            speed: 1.,
            rendered: None,
            gpu_feed: GpuFeed::Auto,
            hold,
        })
    }

    fn duration(&self) -> f64 {
        self.window.end_s - self.window.start_s
    }

    pub fn status(&self, lang: super::language::Language) -> String {
        format!(
            "{}  ·  {:.1}s",
            lang.text(if self.paused { "Paused" } else { "Replay" }),
            self.elapsed
        )
    }

    pub fn running(&self) -> bool {
        !self.paused
    }

    pub fn ended(&self) -> bool {
        self.paused && self.elapsed >= self.duration()
    }

    fn advance(&mut self, seconds: f64) {
        if self.paused {
            return;
        }
        self.elapsed += seconds * self.speed;
        let duration = self.duration();
        if self.elapsed >= duration {
            if self.repeat {
                self.elapsed %= duration;
            } else {
                self.elapsed = duration;
                self.paused = true;
            }
        }
    }

    pub fn tick(&mut self, now: Instant, out: &mut Readout) {
        self.advance(now.saturating_duration_since(self.last_tick).as_secs_f64());
        self.last_tick = now;
        if self.rendered != Some(self.elapsed) {
            *out = self.readout();
            self.rendered = Some(self.elapsed);
        }
    }

    pub(super) fn set_gpu_feed(&mut self, feed: GpuFeed) {
        if self.gpu_feed != feed {
            self.gpu_feed = feed;
            self.rendered = None;
        }
    }

    fn readout(&self) -> Readout {
        let run = &self.session.runs[self.run];
        let limit = if self.elapsed >= self.duration() {
            self.window.end_s
        } else {
            (self.window.start_s + self.elapsed).min(self.window.end_s)
        };
        let end = run.frames.partition_point(|f| f.time_s <= limit);
        // The readout takes what each reading needs, which is up to 20 seconds.
        let recent = &run.frames[self.begin..end];
        // The live HUD also blanks frame metrics after a three-second stall.
        let view = recent
            .last()
            .filter(|f| limit - f.time_s <= 3.)
            .map_or(&[][..], |_| recent);
        let mut sensors = run
            .sensors
            .iter()
            .zip(&self.hold)
            .filter_map(|(track, &hold)| latest(track, self.window.start_s, limit, hold?))
            .collect::<Vec<_>>();
        self.gpu_feed.filter(&mut sensors);
        let mut result = Readout::recent_frames(view, &sensors, self.elapsed, false);
        if view.last().is_some_and(|f| limit - f.time_s > 1.) {
            result.latency_ms = None;
        }
        result
    }

    fn pause_or_restart(&mut self) {
        if self.elapsed >= self.duration() {
            self.elapsed = 0.;
            self.paused = false;
        } else {
            self.paused = !self.paused;
        }
    }
}

/// Account for intentionally slow sensor sources. Require at least two usable
/// intervals before extending the default and bound the work per track.
fn hold_seconds(track: &SensorTrack) -> f64 {
    let step = track.samples.len().div_ceil(256).max(1);
    let mut deltas = track
        .samples
        .windows(2)
        .step_by(step)
        .filter(|pair| pair.iter().all(|s| s.value.is_some()))
        .map(|pair| pair[1].time_s - pair[0].time_s)
        .filter(|&seconds| seconds.is_finite() && seconds > 0.)
        .collect::<Vec<_>>();
    if deltas.len() < 2 {
        return 3.;
    }
    let middle = (deltas.len() - 1) / 2;
    let period = *deltas.select_nth_unstable_by(middle, f64::total_cmp).1;
    (period * 1.75).clamp(3., 15.)
}

/// The layout editor and the built-in replay obey the same freshness limit as
/// scrubbing a recording. Avoid estimating the period for up-to-date readings.
pub(super) fn preview_readings(run: &crate::model::Run, time: f64) -> Vec<SensorTrack> {
    let start = run.frames.first().map_or(0., |f| f.time_s);
    run.sensors
        .iter()
        .filter_map(|track| {
            let end = track.samples.partition_point(|s| s.time_s <= time);
            let age = time - track.samples[..end].last()?.time_s;
            let hold = if age > 3. { hold_seconds(track) } else { 3. };
            latest(track, start, time, hold)
        })
        .collect()
}

/// Use the last reported sample at the cursor, including explicit missing values.
/// Never borrow a future reading or show an old value indefinitely across a gap.
fn latest(track: &SensorTrack, start: f64, time: f64, hold: f64) -> Option<SensorTrack> {
    let after = track.samples.partition_point(|s| s.time_s <= time);
    let sample = *track.samples[..after].last()?;
    if !sample.time_s.is_finite()
        || sample.time_s < start
        || sample.time_s > time
        || time - sample.time_s > hold
    {
        return None;
    }
    Some(SensorTrack {
        key: track.key.clone(),
        name: track.name.clone(),
        unit: track.unit.clone(),
        kind: track.kind.clone(),
        samples: vec![sample],
    })
}

impl Desktop {
    pub(super) fn replay_open_run(&mut self, paused_at: Option<f64>) -> Result<()> {
        ensure!(!self.live.busy(), "Stop the current session before replay");
        let mut replay = Playback::new(self.selected().data.clone(), self.current.run, self.range)?;
        if let Some(position) = paused_at {
            ensure!(
                position.is_finite() && position >= 0.,
                "Invalid playback position"
            );
            replay.elapsed = position.min(replay.duration());
            replay.paused = true;
        }
        replay.set_gpu_feed(self.live.gpu_feed);
        replay.tick(replay.last_tick, &mut self.live.readout);
        self.live.playback = Some(replay);
        Ok(())
    }

    /// Inspect recorded data on a paused, independent clock, including in headless previews.
    pub fn preview_playback_at(&mut self, seconds: f64) -> Result<()> {
        self.replay_open_run(Some(seconds))
    }

    /// Seek and speed changes use a fresh time origin. Also refresh a paused
    /// HUD immediately, since a paused player doesn't request periodic draws.
    fn edit_playback(&mut self, change: impl FnOnce(&mut Playback)) {
        if let Some(playback) = &mut self.live.playback {
            change(playback);
            playback.last_tick = Instant::now();
            playback.tick(playback.last_tick, &mut self.live.readout);
        }
    }

    pub(super) fn playback_controls(&mut self, cx: &mut ViewContext<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let Some(playback) = &self.live.playback else {
            if self.live.busy() {
                return gpui::div();
            }
            let action = if self.range.is_some() {
                "Replay selection"
            } else {
                "Replay open run"
            };
            let title = format!(
                "{}  ·  Run {}",
                self.record_name(self.current.record).unwrap_or_default(),
                self.current.run + 1
            );
            return col()
                .child(
                    row()
                        .flex_wrap()
                        .child(button(
                            "replay-open",
                            lang.text(action),
                            false,
                            true,
                            cx,
                            |app| {
                                if let Err(error) = app.replay_open_run(None) {
                                    app.fail(error);
                                }
                            },
                        ))
                        .child(label(lang.text("Offline"), 12., p.blue))
                        .child(
                            label(&title, 13., p.muted)
                                .id("replay-open-title")
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .tooltip(library_tip(title, p)),
                        ),
                )
                .child(label(
                    lang.text(
                        "Use recorded frame and sensor data. No trace, sensor access or new file.",
                    ),
                    12.,
                    p.muted,
                ));
        };
        let duration = playback.duration();
        let action = if playback.elapsed >= duration {
            "Restart"
        } else if playback.paused {
            "Resume"
        } else {
            "Pause"
        };
        let mut controls = row()
            .flex_wrap()
            .child(button(
                "replay-play",
                lang.text(action),
                true,
                true,
                cx,
                |app| app.edit_playback(Playback::pause_or_restart),
            ))
            .child(button(
                "replay-stop",
                lang.text("Stop replay"),
                false,
                true,
                cx,
                |app| app.live.stop(),
            ))
            .child(toggle(
                "replay-loop",
                lang.text("Loop"),
                playback.repeat,
                true,
                cx,
                |app, value| app.edit_playback(|playback| playback.repeat = value),
            ));
        for (index, speed) in [0.25, 0.5, 1., 2., 4.].into_iter().enumerate() {
            controls = controls.child(choice(
                ("replay-speed", index),
                format!("{speed}×"),
                playback.speed == speed,
                true,
                cx,
                move |app| app.edit_playback(|playback| playback.speed = speed),
            ));
        }
        let mut panel = col()
            .child(
                row()
                    .flex_wrap()
                    .child(heading(lang.text("Offline replay"), p))
                    .child(label(
                        format!(
                            "Run {}  ·  {:.2} s to {:.2} s",
                            playback.run + 1,
                            playback.window.start_s,
                            playback.window.end_s
                        ),
                        13.,
                        p.muted,
                    ))
                    .child(
                        label(display_name(&playback.session), 13., p.text)
                            .flex_1()
                            .min_w(px(0.))
                            .truncate(),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .child(
                        slider(
                            "replay-position",
                            playback.elapsed,
                            0.,
                            duration,
                            0.001,
                            cx,
                            |app, pos| {
                                app.edit_playback(|playback| {
                                    playback.elapsed = pos.clamp(0., playback.duration())
                                })
                            },
                        )
                        .key_step(duration * KEY_STEP),
                    )
                    .child(label(
                        format!("{:.2} / {duration:.2} s", playback.elapsed),
                        13.,
                        p.text,
                    )),
            )
            .child(controls.child(label(lang.text("Recorded present times"), 12., p.muted)));
        if playback.hold.contains(&None) {
            panel = panel.child(label(
                lang.text("Sensor tracks with unordered times are omitted from playback."),
                12.,
                p.gold,
            ));
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Frame, Run, Sample};
    use std::time::Duration;

    fn recording() -> Arc<Session> {
        let frames = [(10., 40.), (11., 10.), (11., 10.), (12., 20.), (16., 40.)]
            .into_iter()
            .map(|(time_s, ms)| Frame {
                time_s,
                present_ms: Some(ms),
                ..Default::default()
            })
            .collect();
        let sensor = SensorTrack {
            name: "CPU Total".into(),
            unit: "%".into(),
            samples: [
                (10., Some(20.)),
                (11.25, Some(0.)),
                (11.5, None),
                (12., Some(75.)),
            ]
            .into_iter()
            .map(|(time_s, value)| Sample { time_s, value })
            .collect(),
            ..Default::default()
        };
        Arc::new(Session {
            runs: vec![Run {
                frames,
                sensors: vec![sensor],
                ..Default::default()
            }],
            ..Default::default()
        })
    }

    #[test]
    fn a_paused_replay_can_switch_gpu_source_without_resampling_or_writing() {
        let mut record = recording();
        let run = &mut Arc::make_mut(&mut record).runs[0];
        for (provider, celsius) in [("nvidia", 61.), ("hwinfo", 64.)] {
            run.sensors.push(SensorTrack {
                name: "GPU Core".into(),
                kind: "Temperature".into(),
                unit: "°C".into(),
                key: format!("/gpu-{provider}/0/temperature/0"),
                samples: vec![Sample {
                    time_s: 10.,
                    value: Some(celsius),
                }],
            });
        }
        let mut p = Playback::new(record.clone(), 0, None).unwrap();
        p.paused = true;
        let mut values = Readout::default();
        for (feed, expected) in [
            (GpuFeed::Auto, Some(61.)),
            (GpuFeed::Hwinfo, Some(64.)),
            (GpuFeed::Windows, None),
            (GpuFeed::Nvml, Some(61.)),
        ] {
            p.set_gpu_feed(feed);
            p.tick(p.last_tick, &mut values);
            assert_eq!(values.gpu_c, expected);
            assert_eq!(values.cpu_pct, Some(20.));
            assert_eq!(p.elapsed, 0.);
        }
        assert_eq!(record.runs[0].sensors.len(), 3);
    }

    #[test]
    fn editor_and_example_previews_expire_stale_readings() {
        let record = recording();
        let run = &record.runs[0];
        assert_eq!(preview_readings(run, 12.)[0].samples[0].value, Some(75.));
        assert!(preview_readings(run, 15.5).is_empty());
        assert!(preview_readings(run, 0.).is_empty());
    }

    #[test]
    fn replay_cannot_see_future_or_pre_selection_samples_or_bridge_a_stall() {
        let record = recording();
        let mut p = Playback::new(
            record.clone(),
            0,
            Some(Window {
                start_s: 11.,
                end_s: 16.,
            }),
        )
        .unwrap();
        assert!(Arc::ptr_eq(&record, &p.session));
        let v = p.readout();
        assert_eq!(v.fps, Some(100.));
        assert_eq!(v.intervals_ms, [10., 10.]);
        assert!(!v.recording);
        assert_eq!(v.cpu_pct, None);
        p.advance(0.25);
        assert_eq!(p.readout().cpu_pct, Some(0.));
        p.advance(0.25);
        assert_eq!(p.readout().cpu_pct, None);
        p.advance(0.5);
        assert_eq!(p.readout().cpu_pct, Some(75.));
        p.advance(3.5);
        let v = p.readout();
        assert_eq!((v.cpu_pct, v.fps), (None, None));
        p.advance(1.);
        assert_eq!(p.elapsed, 5.);
        assert!(p.paused);
        assert_eq!(p.readout().intervals_ms, [10., 10., 20., 40.]);
        assert_eq!(p.session.runs[0].frames.len(), 5);
    }

    #[test]
    fn stale_pc_latency_expires_even_while_the_replay_still_has_recent_fps() {
        let mut record = recording();
        for frame in &mut Arc::make_mut(&mut record).runs[0].frames {
            frame.latency_ms = Some(17.);
        }
        let mut replay = Playback::new(record, 0, None).unwrap();
        replay.advance(2.5);
        assert_eq!(replay.readout().latency_ms, Some(17.));
        replay.advance(1.);
        assert!(replay.readout().fps.is_some());
        assert!(replay.readout().latency_ms.is_none());
    }

    #[test]
    fn slow_sensors_remain_visible_between_polls_but_expire_during_outages() {
        let mut track = SensorTrack::default();
        for t in [0., 5., 10., 40.] {
            track.samples.push(Sample {
                time_s: t,
                value: Some(t),
            });
        }
        let hold = hold_seconds(&track);
        assert_eq!(
            latest(&track, 0., 4.9, hold).unwrap().samples[0].value,
            Some(0.)
        );
        assert!(latest(&track, 0., 29., hold).is_none());
        track.samples[1].value = None;
        assert_eq!(latest(&track, 0., 5., hold).unwrap().samples[0].value, None);
        assert_eq!(hold_seconds(&track), 3.);
    }

    #[test]
    fn clock_can_pause_loop_change_speed_and_seek_backwards() {
        let mut p = Playback::new(recording(), 0, None).unwrap();
        let mut v = Readout::default();
        let before = p.last_tick;
        p.speed = 2.;
        p.repeat = true;
        p.tick(before + Duration::from_millis(3500), &mut v);
        assert_eq!(p.elapsed, 1.);
        assert_eq!(v.intervals_ms.len(), 3);
        p.paused = true;
        p.tick(before + Duration::from_secs(120), &mut v);
        assert_eq!(p.elapsed, 1.);
        p.elapsed = 0.;
        p.tick(before + Duration::from_secs(121), &mut v);
        assert_eq!(v.intervals_ms, [40.]);
        assert_eq!(v.cpu_pct, Some(20.));
        assert!(!p.running());
    }

    #[test]
    fn paused_seeks_and_restart_refresh_the_preview_without_waiting_for_the_next_tick() {
        let mut app = Desktop::default();
        app.preview_playback_at(0.).unwrap();
        app.edit_playback(|p| p.elapsed = 1.5);
        assert_eq!(app.live.readout.elapsed_s, 1.5);
        assert!(!app.live.needs_repaint());
        app.edit_playback(|p| p.elapsed = p.duration());
        assert!(app.live.playback.as_ref().unwrap().ended());
        app.edit_playback(Playback::pause_or_restart);
        assert_eq!(app.live.readout.elapsed_s, 0.);
        assert!(app.live.needs_repaint());
        assert!(!app.jobs.busy());
    }

    /// Uses the simulated platform. No window, no trace and no real keyboard.
    #[cfg(debug_assertions)]
    #[test]
    fn arrow_and_page_keys_seek_by_a_visible_part_of_the_replay() {
        use gpui::{Modifiers, TestAppContext};
        let mut test = TestAppContext::builder()
            .with_seed(0)
            .with_text_system(
                gpui_platform_windows::text_system().expect("DirectWrite initialization"),
            )
            .build();
        let (app, mut view) = test.add_window_view(|_, _| {
            let mut app = Desktop::default();
            app.select_page(crate::desktop::Page::Capture);
            app.preview_playback_at(0.).unwrap();
            app
        });
        view.simulate_resize(gpui::size(px(1300.), px(852.)));
        view.simulate_accessibility_activation();
        test.run_until_parked_with_frame();
        let slider = view.debug_bounds("replay-position").unwrap();
        view.simulate_click(slider.center(), Modifiers::none());
        let position = |test: &TestAppContext| {
            app.read_with(test, |app, _| {
                let replay = app.live.playback.as_ref().unwrap();
                (replay.elapsed, replay.duration())
            })
        };
        for (keys, expected) in [
            ("home", 0.),
            ("right", 0.01),
            ("right up", 0.03),
            ("left", 0.02),
            ("pageup pageup", 0.22),
            ("pagedown down", 0.11),
            ("end", 1.),
            ("left", 0.99),
        ] {
            for key in keys.split(' ') {
                view.simulate_keystrokes(key);
                test.run_until_parked_with_frame();
            }
            let (elapsed, duration) = position(&test);
            assert!(
                (elapsed / duration - expected).abs() < 1e-3,
                "{keys}: {elapsed}"
            );
        }
        // A screen reader moves the value by the same step.
        let (_, duration) = position(&test);
        view.update(|window, cx| {
            window.draw(cx);
            let tree = window.last_a11y_tree_update().unwrap();
            let (_, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.author_id() == Some("replay-position"))
                .unwrap();
            assert_eq!(node.numeric_value_step(), Some(duration * KEY_STEP));
        });
        test.quit();
    }

    #[test]
    fn invalid_clocks_do_not_distort_the_hud() {
        let mut record = recording();
        assert!(Playback::new(record.clone(), 1, None).is_err());
        for (start_s, end_s) in [(4., 8.), (11., 11.), (12., 10.)] {
            assert!(Playback::new(record.clone(), 0, Some(Window { start_s, end_s })).is_err());
        }
        Arc::make_mut(&mut record).runs[0].sensors[0]
            .samples
            .swap(0, 1);
        let playback = Playback::new(record.clone(), 0, None).unwrap();
        assert_eq!(playback.readout().cpu_pct, None);
        assert_eq!(playback.hold, [None]);
        Arc::make_mut(&mut record).runs[0].frames.swap(0, 1);
        assert!(Playback::new(record, 0, None).is_err());
    }

    #[test]
    fn a_replay_cannot_activate_preselected_hardware_or_create_a_capture() {
        let mut app = Desktop::default();
        app.live.sensors = true;
        app.live.hwinfo = true;
        app.live.logical_cpu = true;
        app.live.obs_enabled = true;
        app.live.monitor_only = true;
        let count = app.records.len();
        assert!(app.preview_playback_at(f64::NAN).is_err());
        app.preview_playback_at(4.).unwrap();
        assert!(app.live.replaying() && app.live.busy());
        assert!(!app.live.needs_repaint() && !app.live.monitoring());
        assert_eq!(app.live.readout.elapsed_s, 4.);
        assert!(app.live.readout.fps.is_some());
        assert!(!app.live.readout.recording);
        assert!(app.preview_playback_at(0.).is_err());
        app.advance_capture();
        app.toggle_capture();
        assert!(!app.live.busy() && !app.jobs.busy());
        assert_eq!(app.live.readout.fps, None);
        assert_eq!(app.records.len(), count);
    }
}
