//! Per-pixel Windows HUD. A layered, click-through GL window can lose its alpha on the way
//! to the desktop. Give the compositor the host renderer's premultiplied pixels explicitly.
//! All native resources belong to the UI thread and disappear when the user hides the HUD.

mod win32;

use super::host::{HostHud, margin_pixels};
use super::layout::Metric;
use super::{HudMode, Layout, Monitors, Readout, Stage, fit, place};
use crate::templates::Template;
use anyhow::{Context as _, Result};
use emath::vec2;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

const RETRY: Duration = Duration::from_secs(1);

/// At most 20 updates per second. Give expensive designs breathing room, but never
/// stretch a temporary stall or a display reset into a many-second freeze.
fn interval(elapsed: Duration) -> Duration {
    elapsed
        .saturating_mul(5)
        .clamp(Duration::from_millis(50), RETRY)
}

/// Keep the orbit moving across sessions, but use monotonic time within a session.
fn clock() -> Duration {
    static START: std::sync::OnceLock<(Instant, Duration)> = std::sync::OnceLock::new();
    let (start, initial) = START.get_or_init(|| {
        (
            Instant::now(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default(),
        )
    });
    initial.saturating_add(start.elapsed())
}

#[derive(Default)]
struct Failures(u8);

impl Failures {
    fn retry(&mut self, result: Result<()>) -> Result<bool> {
        if let Err(error) = result {
            self.0 += 1;
            if self.0 >= 3 {
                return Err(error.context("Three attempts to show the floating window failed"));
            }
            return Ok(true);
        }
        self.0 = 0;
        Ok(false)
    }
}

/// Compare the inputs before tessellating, rasterizing or submitting another surface.
/// Templates are immutable and shared. Keep the previous Arc so its address cannot be reused.
struct Painted {
    layout: Layout,
    values: Readout,
    stage: Stage,
    design: Option<(Arc<Template>, f32)>,
    orbit_step: Option<u64>,
    mode: HudMode,
}

impl Painted {
    fn same(
        &self,
        layout: &Layout,
        values: &Readout,
        stage: Stage,
        design: Option<(&Arc<Template>, f32)>,
        orbit_step: Option<u64>,
        mode: HudMode,
    ) -> bool {
        let same_template = match (&self.design, design) {
            (Some((old, size)), Some((new, scale))) => *size == scale && Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        let shows_clock = design.map_or_else(
            || layout.shows(Metric::Capture),
            |(template, _)| template.shows_clock(),
        );
        same_template
            && self.mode == mode
            && self.stage == stage
            && self.orbit_step == orbit_step
            && &self.layout == layout
            && self.values.looks_like(values, shows_clock)
    }
}

#[derive(Default)]
pub(crate) struct FloatingHud {
    renderer: HostHud,
    surface: Option<win32::Surface>,
    next: Option<Instant>,
    /// The window that had the focus at the last update.
    foreground: Option<isize>,
    last_focus: Option<Instant>,
    failures: Failures,
    painted: Option<Painted>,
}

impl FloatingHud {
    pub(crate) fn show(
        &mut self,
        focused: bool,
        layout: &Layout,
        values: &Readout,
        design: Option<(&Arc<Template>, f32)>,
        mode: HudMode,
        target_corner: Option<[i32; 2]>,
    ) -> Result<()> {
        let start = Instant::now();
        if self.next.is_some_and(|next| next > start) {
            return Ok(());
        }
        let layout = layout.normalized();
        let monitors = Monitors::watch();
        let Some(monitor) = monitors.for_target(layout.monitor.as_ref(), target_corner) else {
            // During a display change the desktop can have no monitors for a moment.
            self.surface = None;
            self.painted = None;
            return Ok(());
        };
        let stage = monitor.stage;
        let design = design.map(|(design, scale)| (design, fit(stage, design, scale, mode)));
        let unit = design.map_or(layout.scale, |(_, scale)| scale);
        let switched = self.switched(win32::foreground());
        let lift = self.lift(focused || switched, start);
        let orbit = layout.pixel_orbit.enabled.then(clock);
        let orbit_step = orbit.map(|t| t.as_secs() / u64::from(layout.pixel_orbit.interval_s));
        if self.surface.as_ref().is_some_and(win32::Surface::hidden) {
            // Restoring a window minimized by a display change can steal the focus.
            self.surface = None;
            self.painted = None;
        }
        if !lift
            && self
                .painted
                .as_ref()
                .is_some_and(|last| last.same(&layout, values, stage, design, orbit_step, mode))
        {
            return Ok(());
        }
        let frame = self.renderer.render_at(
            &layout,
            values,
            stage.scale,
            design.map(|(t, scale)| (t.as_ref(), scale)),
            mode,
        )?;
        if frame.pixels.is_empty() {
            self.surface = None;
            self.painted = None;
            self.failures = Failures::default();
            return Ok(());
        }
        let margin = margin_pixels(unit, stage.scale) / stage.scale;
        let size = vec2(frame.width as f32, frame.height as f32) / stage.scale
            - vec2(margin, margin) * 2.0;
        let target = place(&layout, stage, size, margin, orbit);
        let attempt = (|| {
            let surface = match &mut self.surface {
                Some(surface) => surface,
                None => self
                    .surface
                    .insert(win32::Surface::new().context("Creating the HUD window")?),
            };
            surface
                .present(frame, target, lift)
                .context("Compositing the HUD")
        })();
        if self.failures.retry(attempt)? {
            self.surface = None;
            self.painted = None;
            self.next = Instant::now().checked_add(RETRY);
            return Ok(());
        }
        let delay = interval(start.elapsed());
        // Check the orbit boundary on time even after an expensive dashboard pass.
        // Keep the same upper bound of twenty submissions per second.
        let delay = orbit.map_or(delay, |time| {
            layout
                .pixel_orbit
                .wait(time)
                .clamp(Duration::from_millis(50), delay)
        });
        self.painted = Some(Painted {
            layout,
            values: values.clone(),
            stage,
            design: design.map(|(t, scale)| (Arc::clone(t), scale)),
            orbit_step,
            mode,
        });
        self.next = start.checked_add(delay);
        Ok(())
    }

    /// Windows puts a topmost game in front of the HUD whenever the user returns to it, and the main
    /// window can be minimized all the time. So every switch of the foreground window counts.
    fn switched(&mut self, foreground: isize) -> bool {
        let last = self.foreground.replace(foreground);
        last.is_some_and(|last| last != foreground)
    }

    /// A newly focused borderless game can raise its own topmost window. Lift ours once,
    /// without activation, after the switch. Never fight other windows on every update.
    fn lift(&mut self, focused: bool, now: Instant) -> bool {
        if focused {
            self.last_focus = Some(now);
        } else if self
            .last_focus
            .is_some_and(|left| now.saturating_duration_since(left) >= Duration::from_secs(1))
        {
            self.last_focus = None;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Dashboard;

    #[test]
    fn raise_once_after_focus_moves_to_another_window() {
        let mut hud = FloatingHud::default();
        let now = Instant::now();
        assert!(!hud.lift(false, now));
        assert!(!hud.lift(true, now));
        assert!(!hud.lift(false, now + Duration::from_millis(999)));
        assert!(hud.lift(false, now + Duration::from_secs(1)));
        assert!(!hud.lift(false, now + Duration::from_secs(2)));
        assert!(!hud.lift(true, now + Duration::from_secs(3)));
        assert!(!hud.lift(true, now + Duration::from_millis(3900)));
        assert!(!hud.lift(false, now + Duration::from_secs(4)));
        assert!(hud.lift(false, now + Duration::from_secs(5)));
    }

    #[test]
    fn raise_once_after_every_switch_to_another_window() {
        let (game, other) = (7, 8);
        let mut hud = FloatingHud::default();
        let start = Instant::now();
        // RustCapX itself stays minimized.
        let mut raised = |ms, window| {
            let switched = hud.switched(window);
            hud.lift(switched, start + Duration::from_millis(ms))
        };
        assert!(!raised(0, game) && !raised(5000, game));
        // Alt+Tab to another program for a moment and back.
        assert!(!raised(5050, other) && !raised(5700, other));
        assert!(!raised(5750, game) && !raised(6700, game));
        assert!(raised(6750, game));
        assert!(!raised(6800, game) && !raised(60_000, game));
        // And for longer, with the HUD above the other program as well.
        assert!(!raised(60_050, other) && raised(61_050, other) && !raised(90_000, other));
        assert!(!raised(90_050, game) && raised(91_050, game) && !raised(92_050, game));
    }

    #[test]
    fn a_clock_that_runs_on_is_no_change_unless_it_shows() {
        let stage = Stage {
            corner: [0, 0],
            scale: 1.,
            size: [1920, 1080],
        };
        let values = Readout {
            fps: Some(60.),
            elapsed_s: 10.,
            ..Default::default()
        };
        let later = Readout {
            elapsed_s: 10.2,
            ..values.clone()
        };
        let design = |key: &str| {
            let design = serde_json::json!({
                "version": 1,
                "root": {
                    "type": "panel", "width": 200, "height": 60,
                    "children": [{ "type": "metric", "key": key, "valueFormat": "duration" }],
                },
            });
            Arc::new(crate::templates::read(design.to_string().as_bytes()).unwrap())
        };
        let mut timer = Layout::default();
        for item in &mut timer.items {
            item.show |= item.metric == Metric::Capture;
        }
        for (layout, design, shows_clock) in [
            (Layout::default(), None, false),
            (timer.clone(), None, true),
            (timer, Some(design("fpsCurrent")), false),
            (Layout::default(), Some(design("captureTimer")), true),
        ] {
            let painted = Painted {
                layout: layout.clone(),
                values: values.clone(),
                stage,
                design: design.clone().map(|design| (design, 1.)),
                orbit_step: None,
                mode: HudMode::Live,
            };
            let design = design.as_ref().map(|design| (design, 1.));
            let same = |values: &Readout| {
                painted.same(&layout, values, stage, design, None, HudMode::Live)
            };
            assert!(same(&values));
            assert_eq!(same(&later), !shows_clock);
            let faster = Readout {
                fps: Some(61.),
                ..later.clone()
            };
            assert!(!same(&faster));
        }
    }

    #[test]
    fn fitted_design_stays_on_a_monitor_with_fractional_scaling() {
        let template = Dashboard::Display.template().unwrap();
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for size in [[801, 575], [1024, 591], [1155, 720]] {
                let stage = Stage {
                    scale,
                    size,
                    corner: [-size[0], 0],
                };
                for mode in [HudMode::Live, HudMode::Replay] {
                    let unit = fit(stage, &template, 3.0, mode);
                    let border = margin_pixels(unit, scale);
                    let pixels = (mode.bounds(template.size() * unit) * scale).ceil()
                        + vec2(border, border) * 2.0;
                    assert!(pixels.x <= size[0] as f32 && pixels.y <= size[1] as f32);
                    assert_eq!(fit(stage, &template, 0.25, mode), 0.25);
                }
            }
        }
    }

    #[test]
    fn repaint_frequency_is_bounded_even_during_pointer_motion() {
        assert_eq!(interval(Duration::ZERO), Duration::from_millis(50));
        assert_eq!(
            interval(Duration::from_millis(20)),
            Duration::from_millis(100)
        );
        assert_eq!(interval(Duration::MAX), RETRY);
    }

    #[test]
    fn retries_are_bounded_and_a_success_clears_the_failure_count() {
        let fail = || Err(anyhow::anyhow!("simulated compositor error"));
        let mut attempts = Failures::default();
        assert!(attempts.retry(fail()).unwrap());
        assert!(attempts.retry(fail()).unwrap());
        assert!(!attempts.retry(Ok(())).unwrap());
        assert!(attempts.retry(fail()).unwrap());
        assert!(attempts.retry(fail()).unwrap());
        assert!(attempts.retry(fail()).is_err());
    }

    #[test]
    fn unchanged_frames_skip_the_renderer_but_every_visible_change_reaches_it() {
        let template = Arc::new(Dashboard::Display.template().unwrap());
        let stage = Stage {
            corner: [0, 0],
            scale: 1.25,
            size: [1920, 1080],
        };
        let layout = Layout::default();
        let values = Readout {
            fps: Some(100.),
            ..Default::default()
        };
        let previous = Painted {
            layout: layout.clone(),
            values: values.clone(),
            stage,
            design: Some((Arc::clone(&template), 1.0)),
            orbit_step: Some(10),
            mode: HudMode::Live,
        };
        let design = Some((&template, 1.0));
        assert!(previous.same(&layout, &values, stage, design, Some(10), HudMode::Live));
        assert!(!previous.same(&layout, &values, stage, design, Some(11), HudMode::Live));
        assert!(!previous.same(
            &layout,
            &values,
            Stage {
                scale: 1.5,
                ..stage
            },
            design,
            Some(10),
            HudMode::Live
        ));
        assert!(!previous.same(&layout, &values, stage, None, Some(10), HudMode::Live));
        assert!(!previous.same(
            &layout,
            &values,
            stage,
            Some((&template, 1.1)),
            Some(10),
            HudMode::Live
        ));
        let replacement = Arc::new(Dashboard::Graphics.template().unwrap());
        assert!(!previous.same(
            &layout,
            &values,
            stage,
            Some((&replacement, 1.0)),
            Some(10),
            HudMode::Live
        ));
        assert!(!previous.same(&layout, &values, stage, design, Some(10), HudMode::Replay));
        let mut changed = values.clone();
        changed.intervals_ms.push(12.);
        assert!(!previous.same(&layout, &changed, stage, design, Some(10), HudMode::Live));
        let mut moved = layout.clone();
        moved.offset[0] += 15.;
        assert!(!previous.same(&moved, &values, stage, design, Some(10), HudMode::Live));
    }
}
