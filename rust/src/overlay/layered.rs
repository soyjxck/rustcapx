//! Per-pixel Windows HUD. A layered, click-through GL window can lose its alpha on the way
//! to the desktop. Give the compositor the host renderer's premultiplied pixels explicitly.
//! All native resources belong to the UI thread and disappear when the user hides the HUD.

mod win32;

use super::host::{HostHud, margin_pixels};
use super::{HudMode, Layout, MARGIN, Monitors, Readout, Stage, clock, monitors, place};
use crate::templates::{MAX_SCALE, MIN_SCALE, Template};
use anyhow::{Context as _, Result};
use egui::{Context, vec2};
use std::sync::Arc;
use std::time::{Duration, Instant};

const RETRY: Duration = Duration::from_secs(1);

/// At most 20 updates per second. Give expensive designs breathing room, but never
/// stretch a temporary stall or a display reset into a many-second freeze.
fn interval(elapsed: Duration) -> Duration {
    elapsed
        .saturating_mul(5)
        .clamp(Duration::from_millis(50), RETRY)
}

fn repaint_after(ctx: &Context, delay: Duration) {
    // egui subtracts predicted_dt. Without this adjustment the last part of a wait
    // turns into a series of immediate repaints of the entire main window.
    let predicted = ctx.input(|i| Duration::try_from_secs_f32(i.predicted_dt).unwrap_or_default());
    ctx.request_repaint_after(delay.saturating_add(predicted));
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
        same_template
            && self.mode == mode
            && self.stage == stage
            && self.orbit_step == orbit_step
            && &self.values == values
            && &self.layout == layout
    }
}

#[derive(Default)]
pub(crate) struct FloatingHud {
    renderer: HostHud,
    surface: Option<win32::Surface>,
    next: Option<Instant>,
    last_focus: Option<f64>,
    failures: Failures,
    painted: Option<Painted>,
}

impl FloatingHud {
    pub(crate) fn show(
        &mut self,
        ctx: &Context,
        layout: &Layout,
        values: &Readout,
        design: Option<(&Arc<Template>, f32)>,
        mode: HudMode,
        target_corner: Option<[i32; 2]>,
    ) -> Result<()> {
        let start = Instant::now();
        if let Some(next) = self.next.filter(|&next| next > start) {
            repaint_after(ctx, next - start);
            return Ok(());
        }
        let layout = layout.normalized();
        repaint_after(ctx, monitors::INTERVAL);
        let monitors = Monitors::watch(ctx);
        let Some(monitor) = monitors.for_target(layout.monitor.as_ref(), target_corner) else {
            // During a display change the desktop can have no monitors for a moment.
            self.surface = None;
            self.painted = None;
            return Ok(());
        };
        let stage = monitor.stage;
        let design = design.map(|(design, scale)| (design, fit(stage, design, scale, mode)));
        let unit = design.map_or(layout.scale, |(_, scale)| scale);
        let lift = self.lift(ctx);
        let orbit = layout.pixel_orbit.enabled.then(|| {
            let instant = clock(ctx);
            repaint_after(ctx, layout.pixel_orbit.wait(instant));
            instant
        });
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
            repaint_after(ctx, RETRY);
            return Ok(());
        }
        self.painted = Some(Painted {
            layout,
            values: values.clone(),
            stage,
            design: design.map(|(t, scale)| (Arc::clone(t), scale)),
            orbit_step,
            mode,
        });
        self.next = start.checked_add(interval(start.elapsed()));
        Ok(())
    }

    /// A newly focused borderless game can raise its own topmost window. Lift ours once,
    /// without activation, after the switch. Never fight other windows on every update.
    fn lift(&mut self, ctx: &Context) -> bool {
        let (focused, now) = ctx.input(|i| (i.focused, i.time));
        if focused {
            self.last_focus = Some(now);
        } else if let Some(left) = self.last_focus {
            let remaining = left + 1.0 - now;
            if remaining <= 0.0 {
                self.last_focus = None;
                return true;
            }
            repaint_after(ctx, Duration::from_secs_f64(remaining));
        }
        false
    }
}

fn fit(stage: Stage, template: &Template, scale: f32, mode: HudMode) -> f32 {
    // The renderer rounds each transparent margin up separately. Reserve those two extra
    // physical pixels so a fitted dashboard cannot extend onto an adjacent monitor.
    let logical = (stage.extent() - vec2(2.0, 2.0)) / stage.scale;
    let room =
        (logical - vec2(0., mode.label().y)) / (template.size() + vec2(2.0 * MARGIN, 2.0 * MARGIN));
    scale.min(room.min_elem()).clamp(MIN_SCALE, MAX_SCALE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Dashboard;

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
