//! Live readings in a small window of its own above the game.
//!
//! The window stays on top, lets the mouse through and has a transparent background. Nothing is
//! loaded into a game, so it shows above windowed and borderless games but not above exclusive
//! fullscreen. It sits on the main monitor or on the one the user chose, for as long as that is
//! connected.
//!
//! The desktop polls the native window while enabled. A single software renderer
//! supplies its premultiplied bitmap, studio previews and OBS. Pixel orbit applies
//! to the entire window, including any imported dashboard.

pub(crate) mod fonts;
mod graph;
pub mod host;
mod hud;
#[cfg(all(windows, feature = "desktop"))]
pub(crate) mod layered;
pub(crate) mod layout;
#[cfg_attr(not(all(windows, feature = "desktop")), allow(dead_code))]
pub(crate) mod monitors;
pub(crate) mod orbit;
pub(crate) mod paint;
pub mod profile;
mod readout;
mod software;

pub use layout::Layout;
#[cfg(all(windows, feature = "desktop"))]
pub(crate) use readout::{GpuFeed, LiveState};

use emath::Align2;
use epaint::{Color32, FontId, Pos2, Rect, Vec2, vec2};
#[cfg(all(windows, feature = "desktop"))]
use monitors::Monitors;
#[cfg(any(all(windows, feature = "desktop"), test))]
use monitors::Stage;
use paint::Painter;
#[cfg(any(all(windows, feature = "desktop"), test))]
use std::time::Duration;

/// What the HUD shows. A reading that is not available stays `None` and shows as a dash.
///
/// Which frames each reading covers is decided in one place, the module that fills it in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Readout {
    /// Grouped, numbered CPU readings. A missing thread is never replaced by
    /// the aggregate processor load or by the next thread in the list.
    pub cores: crate::core_readings::Values,
    /// Recent Present rate. The headline and Present graph always share this clock.
    pub fps: Option<f64>,
    /// Source for the rolling percentiles, low averages and stutter share.
    /// Display requires recent, well-covered observations. Otherwise use Present.
    /// Completed series rows are separate and keep their original Present metrics.
    pub stats_timing: crate::model::Timing,
    /// 1% percentile in FPS.
    pub p1: Option<f64>,
    pub gpu_w: Option<f64>,
    pub gpu_c: Option<f64>,
    pub gpu_hotspot_c: Option<f64>,
    pub vram_c: Option<f64>,
    pub gpu_fan_rpm: Option<f64>,
    pub gpu_fan_pct: Option<f64>,
    pub gpu_pct: Option<f64>,
    pub cpu_pct: Option<f64>,
    pub gpu_mhz: Option<f64>,
    pub gpu_memory_mhz: Option<f64>,
    pub vram_gb: Option<f64>,
    pub vram_total_gb: Option<f64>,
    pub vram_pct: Option<f64>,
    pub ram_gb: Option<f64>,
    pub ram_total_gb: Option<f64>,
    pub ram_pct: Option<f64>,
    pub cpu_c: Option<f64>,
    pub cpu_w: Option<f64>,
    pub cpu_mhz: Option<f64>,
    /// Means over the frames of the frame time that the HUD shows, about half a second.
    pub cpu_busy_ms: Option<f64>,
    pub gpu_busy_ms: Option<f64>,
    /// Only for imported designs. The HUD's own rows show what happens now.
    pub average: Averages,
    /// Mean instrumented PC latency in the last second of captured rows.
    /// Missing if fewer than 40% of those rows carry a positive, finite sample.
    pub latency_ms: Option<f64>,
    pub animation_ms: Option<f64>,
    pub low1_fps: Option<f64>,
    pub low01_fps: Option<f64>,
    pub p01_fps: Option<f64>,
    pub low02_fps: Option<f64>,
    pub p02_fps: Option<f64>,
    /// Average interval between display changes in the last half second.
    pub display_ms: Option<f64>,
    /// How old the last row with a display change is, relative to the last row.
    /// This comes from row timestamps and cannot establish input or display latency.
    pub display_age_ms: f64,
    /// Up to 240 valid display intervals, oldest first.
    pub display_intervals_ms: Vec<f64>,
    pub stutter_pct: Option<f64>,
    /// Present intervals, oldest first. The graph shows up to 240 of them.
    pub intervals_ms: Vec<f64>,
    pub elapsed_s: f64,
    pub recording: bool,
    /// The completed runs of a benchmark, oldest first. The run history shows up to ten of them.
    pub history: Vec<crate::model::Metrics>,
}

/// What the designs of CapFrameX call an average: over the last 20 seconds of Present times, all
/// of it from the same frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Averages {
    pub fps: Option<f64>,
    pub cpu_busy_ms: Option<f64>,
    pub gpu_busy_ms: Option<f64>,
    /// How far GPU busy is from the frame time, in percent of that.
    pub gpu_busy_deviation_pct: Option<f64>,
}

/// Anything else among the intervals is a gap in the data.
fn is_frame(ms: f64) -> bool {
    ms > 0.0 && ms < 1e6
}

/// Transparent space around the panel, so that rounding to pixels never cuts off its edge.
const MARGIN: f32 = 2.0;
/// A replay can keep running after the user switches away from the desktop.
/// Keep its label outside the design so an imported dashboard cannot hide it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HudMode {
    Live,
    Replay,
}

impl HudMode {
    /// Dimensions in desktop points. These stay readable even on a tiny preset.
    fn label(self) -> Vec2 {
        match self {
            Self::Replay => vec2(80., 24.),
            Self::Live => Vec2::ZERO,
        }
    }

    fn bounds(self, content: Vec2) -> Vec2 {
        let label = self.label();
        vec2(content.x.max(label.x), content.y + label.y)
    }

    /// Returns the origin of the unmodified dashboard.
    fn paint(self, p: &Painter, origin: Pos2, scale: f32) -> Pos2 {
        if self == Self::Live {
            return origin;
        }
        let base = Color32::from_rgb(0x0b, 0x0c, 0x0e);
        let size = self.label() * scale;
        let rect = Rect::from_min_size(origin, size - vec2(0., 4. * scale));
        p.rect_filled(rect, 10, Color32::WHITE);
        p.circle_filled(rect.left_center() + vec2(11. * scale, 0.), 3. * scale, base);
        p.text(
            rect.center() + vec2(6. * scale, 0.),
            Align2::CENTER_CENTER,
            "REPLAY",
            FontId::proportional(12. * scale),
            base,
        );
        origin + vec2(0., size.y)
    }
}

#[cfg(any(all(windows, feature = "desktop"), test))]
/// Where the window belongs on the desktop, in physical pixels. `size` is that of the HUD and
/// `margin` the space around it, both in logical pixels. `orbit` is the time for the pixel orbit.
fn place(
    layout: &Layout,
    stage: Stage,
    size: Vec2,
    margin: f32,
    orbit: Option<Duration>,
) -> [i32; 2] {
    let screen = stage.extent();
    let offset = stage.scale * Vec2::from(layout.offset);
    let margin = Vec2::splat(stage.scale * margin);
    let hud = stage.scale * size;
    let window = hud + 2.0 * margin;
    let mut corner = layout.anchor.place(offset, hud, screen).to_vec2() - margin;
    if layout.monitor.is_some() {
        // The space around the HUD stays on a chosen monitor, too. Right beside that can be the
        // main one, where the window would be in the way of a game.
        let room = (screen - window).max(Vec2::ZERO);
        corner = corner.clamp(Vec2::ZERO, room.floor());
    }
    // The window ends up on whole pixels anyway. Rounding first makes every move of the pixel orbit
    // exactly one long, and a monitor at negative coordinates no different from the others.
    let mut place = corner.round();
    if let Some(time) = orbit {
        let room = layout.anchor.room(place.to_pos2(), window, screen);
        let room = [room.x as u32, room.y as u32];
        let [x, y] = layout.pixel_orbit.offset(time, room);
        place += layout.anchor.inward() * vec2(x as f32, y as f32);
    }
    let [x, y] = whole(place);
    [stage.corner[0] + x, stage.corner[1] + y]
}

#[cfg(any(all(windows, feature = "desktop"), test))]
fn whole(place: Vec2) -> [i32; 2] {
    [place.x.round() as i32, place.y.round() as i32]
}

#[cfg(any(all(windows, feature = "desktop"), test))]
fn fit(stage: Stage, template: &crate::templates::Template, scale: f32, mode: HudMode) -> f32 {
    // The renderer rounds each transparent margin up separately. Reserve those two extra
    // physical pixels so a fitted dashboard cannot extend onto an adjacent monitor.
    let logical = (stage.extent() - vec2(2.0, 2.0)) / stage.scale;
    let room =
        (logical - vec2(0., mode.label().y)) / (template.size() + vec2(2.0 * MARGIN, 2.0 * MARGIN));
    crate::templates::normalized_scale(scale.min(room.min_elem()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use host::{HostHud, margin_pixels};
    use layout::{Anchor, Metric, Preset};
    use monitors::{Monitor, simulated::monitor};
    use orbit::PixelOrbit;

    fn on(monitor: &Monitor) -> Layout {
        Layout {
            monitor: Some(monitor.choice()),
            ..Default::default()
        }
    }

    #[test]
    fn an_imported_design_shrinks_to_fit_on_the_chosen_monitor() {
        check_monitor_fit(include_bytes!(
            "../../fixtures/synthetic/layouts/strip.json"
        ));
    }

    #[test]
    #[ignore = "requires fixtures/overlay-templates"]
    fn compatibility_monitor_fit() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fixtures/overlay-templates/OLED-Minimal.json");
        check_monitor_fit(&std::fs::read(path).unwrap());
    }

    fn check_monitor_fit(input: &[u8]) {
        let design = crate::templates::read(input).unwrap();
        let small = monitor("Small", [-640, 0], [640, 360], 1.25);
        let layout = on(&small);
        let stage = small.stage;
        let unit = fit(stage, &design, 3., HudMode::Live);
        let mut hud = HostHud::default();
        let image = hud
            .render_at(
                &layout,
                &Readout::default(),
                stage.scale,
                Some((&design, unit)),
                HudMode::Live,
            )
            .unwrap();
        let margin = margin_pixels(unit, stage.scale) / stage.scale;
        let size =
            vec2(image.width as f32, image.height as f32) / stage.scale - Vec2::splat(2. * margin);
        let [x, y] = place(&layout, stage, size, margin, None);
        assert!(x >= -640 && x + image.width as i32 <= 0);
        assert!(y >= 0 && y + image.height as i32 <= 360);
        assert!((638..=640).contains(&image.width) || (358..=360).contains(&image.height));
    }

    #[test]
    fn a_window_never_reaches_from_a_chosen_monitor_to_the_next_one() {
        let other = monitor("Other", [-1921, 35], [1921, 1081], 1.25);
        let Stage {
            corner,
            size: screen,
            scale,
        } = other.stage;
        let mut layout = on(&other);
        layout.offset = [0.0, 0.0];
        // A small HUD, and one that fills the monitor with the space around it.
        let full = other.stage.extent() / scale - Vec2::splat(2.0 * MARGIN + 0.3);
        for size in [vec2(213.0, 97.0), full] {
            for anchor in Anchor::ALL {
                layout.anchor = anchor;
                for step in 0..100 {
                    let time = Duration::from_secs(180 * step);
                    let place = place(&layout, other.stage, size, MARGIN, Some(time));
                    let window = whole(scale * (size + Vec2::splat(2.0 * MARGIN)));
                    for axis in 0..2 {
                        let start = place[axis] - corner[axis];
                        let end = start + window[axis];
                        assert!(start >= 0, "{anchor:?}: {start}");
                        assert!(end <= screen[axis], "{anchor:?}: {end}");
                    }
                }
            }
        }

        // On the main monitor, a HUD without an offset still touches the edge, as it always did.
        layout.monitor = None;
        layout.anchor = Anchor::TopLeft;
        let main = monitor("Main", [0, 0], [1920, 1080], 1.0);
        let place = place(&layout, main.stage, vec2(213.0, 97.0), MARGIN, None);
        assert_eq!(place, [-2, -2]);
    }

    #[test]
    fn the_pixel_orbit_moves_the_window_inward_one_pixel_at_a_time() {
        for scale in [1., 1.25, 1.5] {
            for corner in [[0, 0], [-2560, -400]] {
                let stage = Stage {
                    corner,
                    size: [2560, 1440],
                    scale,
                };
                for anchor in Anchor::ALL {
                    let mut layout = Layout::default();
                    layout.hang_at(anchor);
                    layout.pixel_orbit = PixelOrbit {
                        enabled: true,
                        interval_s: 10,
                        radius_px: 2,
                    };
                    let location = |time| {
                        let [x, y] = place(&layout, stage, vec2(200., 140.), MARGIN, time);
                        vec2(x as f32, y as f32)
                    };
                    let rest = location(None);
                    let mut last = Vec2::ZERO;
                    for step in 0..18 {
                        let shifted = location(Some(Duration::from_secs(10 * step)));
                        let offset = anchor.inward() * (shifted - rest);
                        assert!(offset.min_elem() >= 0. && offset.max_elem() <= 2.);
                        let delta = (offset - last).abs();
                        assert_eq!(delta.x + delta.y, if step == 0 { 0. } else { 1. });
                        last = offset;
                    }
                }
            }
        }
    }

    #[test]
    fn the_hud_and_an_imported_design_share_the_pixel_orbit() {
        check_pixel_orbit(include_bytes!(
            "../../fixtures/synthetic/layouts/strip.json"
        ));
    }

    #[test]
    #[ignore = "requires fixtures/overlay-templates"]
    fn compatibility_pixel_orbit() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fixtures/overlay-templates/OLED-Minimal.json");
        check_pixel_orbit(&std::fs::read(path).unwrap());
    }

    fn check_pixel_orbit(input: &[u8]) {
        let design = crate::templates::read(input).unwrap();
        let mut layout = Layout::default();
        layout.hang_at(Anchor::BottomRight);
        layout.pixel_orbit.enabled = true;
        let stage = Stage {
            corner: [0, 0],
            size: [3840, 2160],
            scale: 1.5,
        };
        let mut hud = HostHud::default();
        for dashboard in [None, Some((&design, 1.))] {
            let frame = hud
                .render_at(
                    &layout,
                    &Readout::default(),
                    stage.scale,
                    dashboard,
                    HudMode::Live,
                )
                .unwrap();
            let margin = margin_pixels(1., stage.scale) / stage.scale;
            let size = vec2(frame.width as f32, frame.height as f32) / stage.scale
                - Vec2::splat(2. * margin);
            let rest = place(&layout, stage, size, margin, None);
            let moved = place(
                &layout,
                stage,
                size,
                margin,
                Some(Duration::from_secs(8 * 180)),
            );
            assert_eq!([rest[0] - moved[0], rest[1] - moved[1]], [5, 1]);
        }
    }

    #[test]
    fn preview_cells_match_the_pixels_at_each_scale_without_changing_the_layout() {
        let mut hud = HostHud::default();
        for preset in Preset::ALL {
            let mut layout = Layout::default();
            preset.apply(&mut layout);
            let extra = matches!(preset, Preset::Minimal | Preset::Strip);
            layout.monitor = extra.then(|| monitor("Other", [-2560, 0], [2560, 1440], 1.).choice());
            layout.pixel_orbit.enabled = extra;
            for item in &mut layout.items {
                item.show |= extra && item.metric == Metric::History;
            }
            let before = layout.clone();
            for density in [1., 1.25, 1.5] {
                let frame = hud
                    .render_at(&layout, &Readout::default(), density, None, HudMode::Live)
                    .unwrap();
                let bounds =
                    Rect::from_min_size(Pos2::ZERO, vec2(frame.width as f32, frame.height as f32));
                assert_eq!(layout, before, "{preset:?} at {density}");
                assert!(!hud.cells().is_empty());
                assert_eq!(
                    hud.cells().len(),
                    layout.items.iter().filter(|item| item.show).count()
                );
                for (metric, cell) in hud.cells() {
                    assert!(layout.shows(*metric));
                    assert!(bounds.contains_rect(*cell));
                }
            }
        }
    }

    #[test]
    fn damaged_layout_is_repaired_before_the_preview_is_painted() {
        let mut layout = Layout::default();
        layout.items.truncate(1);
        layout.scale = 1000.;
        let correct = layout.normalized();
        assert_eq!(correct.items.len(), Metric::ALL.len());
        assert_eq!(correct.scale, 3.);
        let mut hud = HostHud::default();
        let image = hud
            .render(&layout, &Readout::default())
            .unwrap()
            .pixels
            .to_vec();
        assert!(hud.render(&correct, &Readout::default()).unwrap().pixels == image);
    }
}
