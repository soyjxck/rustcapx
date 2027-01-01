//! Live readings in a small window of its own above the game.
//!
//! The window stays on top, lets the mouse through and has a transparent background. Nothing is
//! loaded into a game, so it shows above windowed and borderless games but not above exclusive
//! fullscreen. It sits on the main monitor or on the one the user chose, for as long as that is
//! connected.
//!
//! [`editor`](editor()) edits a [`Layout`] and [`show`] shows it. A layout does not say whether the
//! HUD is on: its window exists for as long as [`show`] is called in every pass.
//!
//! A layout can turn on a pixel orbit against burn-in on OLED panels. It moves the window, and with
//! it whatever the window shows: the HUD or, with [`show_template`], an imported design.
//!
//! The portable viewport helpers use the main window's transparent eframe surface. On Windows
//! the desktop instead sends a premultiplied bitmap directly to the compositor. A click-through
//! OpenGL viewport can show correct text over a black rectangle even on a transparent surface.

mod editor;
mod graph;
pub mod host;
mod hud;
#[cfg(windows)]
pub(crate) mod layered;
mod layout;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod monitors;
mod orbit;
pub mod profile;
mod readout;
#[doc(hidden)]
pub mod software;

pub use editor::editor;
pub use layout::Layout;
pub(crate) use readout::GpuFeed;

use eframe::egui::{
    Context, Id, LayerId, Pos2, Vec2, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId,
    ViewportInfo, WindowLevel, vec2,
};
use hud::Hud;
use monitors::{MAIN_CORNER, Monitors, Stage};
use std::time::{Duration, SystemTime};

/// What the HUD shows. A reading that is not available stays `None` and shows as a dash.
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
    pub cpu_busy_ms: Option<f64>,
    pub gpu_busy_ms: Option<f64>,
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

/// Anything else among the intervals is a gap in the data.
fn is_frame(ms: f64) -> bool {
    ms > 0.0 && ms < 1e6
}

/// Transparent space around the panel, so that rounding to pixels never cuts off its edge.
const MARGIN: f32 = 2.0;
/// How often the window is sent to a place it does not reach.
const TRIES: u32 = 8;
/// A monitor whose size nobody knows, in points.
const USUAL_SCREEN: Vec2 = vec2(1920.0, 1080.0);

/// A replay can keep running after the user switches away from the desktop.
/// Keep its label outside the design so an imported dashboard cannot hide it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HudMode {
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
    fn paint(self, ctx: &Context, origin: Pos2, scale: f32) -> Pos2 {
        if self == Self::Live {
            return origin;
        }
        use crate::palette::DARK;
        let p = ctx.layer_painter(LayerId::background());
        let size = self.label() * scale;
        let rect = egui::Rect::from_min_size(origin, size - vec2(0., 4. * scale));
        p.rect_filled(rect, 10, DARK.text);
        p.circle_filled(
            rect.left_center() + vec2(11. * scale, 0.),
            3. * scale,
            DARK.base,
        );
        p.text(
            rect.center() + vec2(6. * scale, 0.),
            egui::Align2::CENTER_CENTER,
            "REPLAY",
            egui::FontId::proportional(12. * scale),
            DARK.base,
        );
        origin + vec2(0., size.y)
    }
}

/// Shows the HUD. Call it in every pass of the main window while the HUD is on; the window closes
/// after the first pass without it. Without windows of their own, as in tests, it does nothing.
///
/// The HUD is painted along with the main window, so ask for a repaint whenever the readings change.
pub fn show(ctx: &Context, layout: &Layout, readout: &Readout) {
    show_with_mode(ctx, layout, readout, None, HudMode::Live);
}

/// An imported layout shares the editor's monitor, anchor and pixel orbit and the same
/// click-through viewport.
pub fn show_template(
    ctx: &Context,
    layout: &Layout,
    readout: &Readout,
    design: &crate::templates::Template,
    scale: f32,
) {
    show_with_mode(ctx, layout, readout, Some((design, scale)), HudMode::Live);
}

pub(crate) fn show_with_mode(
    ctx: &Context,
    layout: &Layout,
    readout: &Readout,
    design: Option<(&crate::templates::Template, f32)>,
    mode: HudMode,
) {
    // Inside the app, the HUD would cover the app instead of the game.
    if ctx.embed_viewports() {
        return;
    }
    let layout = layout.normalized();
    let stage = stage(ctx, &layout);
    // Keep the HUD and its label at desktop scale when the app is zoomed.
    let zoom = ctx.zoom_factor();
    let bounds = |size: Vec2| mode.bounds(size * zoom) / zoom;
    if let Some((design, scale)) = design {
        let available = screen(ctx, stage) - vec2(0., mode.label().y / zoom);
        let room = available / (design.size() + Vec2::splat(2. * MARGIN));
        let unit = (scale / zoom)
            .min(room.min_elem())
            .clamp(crate::templates::MIN_SCALE, crate::templates::MAX_SCALE);
        window(
            ctx,
            &layout,
            stage,
            bounds(unit * design.size()),
            unit,
            |ctx, _, origin| {
                let origin = mode.paint(ctx, origin, 1. / zoom);
                paint_template(ctx, origin, design, readout, unit);
            },
        );
    } else if let Some(hud) = Hud::new(ctx, &layout, readout) {
        let unit = layout.scale / zoom;
        window(
            ctx,
            &layout,
            stage,
            bounds(unit * hud.size),
            unit,
            |ctx, id, origin| {
                let painter = ctx.layer_painter(LayerId::background());
                let origin = mode.paint(ctx, origin, 1. / zoom);
                hud.paint(&painter, id.0, origin, unit, &layout, readout);
            },
        );
    }
}

fn paint_template(
    ctx: &Context,
    origin: Pos2,
    design: &crate::templates::Template,
    readout: &Readout,
    unit: f32,
) {
    let mut ui = egui::Ui::new(
        ctx.clone(),
        egui::Id::new("overlay design"),
        egui::UiBuilder::new()
            .layer_id(LayerId::background())
            .max_rect(egui::Rect::from_min_size(origin, unit * design.size())),
    );
    design.draw(&mut ui, readout, unit);
}

/// The chosen monitor or, while that is not connected, the main one. `None` is the main monitor
/// without a choice. Its window sees how large that is, so nobody has to ask Windows.
fn stage(ctx: &Context, layout: &Layout) -> Option<Stage> {
    let choice = layout.monitor.as_ref()?;
    // A HUD at rest, too, has to notice that its monitor is gone or back.
    ctx.request_repaint_after(monitors::INTERVAL);
    let monitors = Monitors::watch(ctx);
    monitors.home(Some(choice)).map(|monitor| monitor.stage)
}

/// Shows the window and brings it to its place on the `stage`. It is not seen before it is there.
fn window(
    ctx: &Context,
    layout: &Layout,
    stage: Option<Stage>,
    size: Vec2,
    unit: f32,
    paint: impl Fn(&Context, ViewportId, Pos2),
) {
    let zoom = ctx.zoom_factor();
    let id = window_id();
    let trip_id = id.0.with("trip");
    let info = ctx.input(|i| i.raw.viewports.get(&id).cloned());
    if info.is_none() {
        ctx.data_mut(|data| data.remove::<Trip>(trip_id));
    }
    let trip = ctx.data(|data| data.get_temp::<Trip>(trip_id));
    let arrived = trip.and_then(|trip| trip.arrived);
    // Windows 11 can minimize the windows of a monitor that is disconnected. And from another
    // monitor, a window does not see how large the main one is. Either way a new window takes over.
    // It starts on the main monitor and, unlike a restored one, does not take the focus.
    let is_minimized = info.is_some_and(|info| info.minimized == Some(true));
    let is_elsewhere = stage.is_none() && arrived.is_some_and(|corner| corner != MAIN_CORNER);
    if is_minimized || is_elsewhere {
        ctx.request_repaint();
        return;
    }
    // On its way to a chosen monitor, the window stays hidden. Above a game on the main one, even
    // an empty window can keep the frames from their direct way to the screen.
    let is_there = stage.is_none_or(|stage| arrived == Some(stage.corner));
    let orbit = layout.pixel_orbit.enabled.then(|| {
        let now = clock(ctx);
        // Nothing else may ask for a repaint until then: a HUD at rest is the one that burns in.
        ctx.request_repaint_after(layout.pixel_orbit.wait(now));
        now
    });

    let builder = ViewportBuilder::default()
        .with_title("RustCapX HUD")
        // Where a new window starts. No other place is the same at every scale, and the scale only
        // shows once there is a window.
        .with_position(Pos2::ZERO)
        .with_visible(is_there)
        .with_inner_size(size + Vec2::splat(2.0 * MARGIN * unit))
        // Otherwise Windows keeps a window larger than a small HUD needs.
        .with_min_inner_size(Vec2::splat(1.0))
        .with_decorations(false)
        .with_resizable(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_mouse_passthrough(true)
        // Otherwise the window takes the focus from the game when it opens.
        .with_active(false)
        .with_taskbar(false)
        .with_drag_and_drop(false);
    ctx.show_viewport_immediate(id, builder, |ctx, class| {
        if class == ViewportClass::Embedded {
            return;
        }
        // The app still has the window from before its last move. Here its place and its scale are
        // up to date, and eframe takes the same scale to move it after this pass.
        let info = ctx.input(|i| i.viewport().clone());
        let pixels = zoom * info.native_pixels_per_point.unwrap_or(1.0);
        let corner = info.outer_rect.map(|rect| rect.min.to_vec2());
        let at = corner.map(|corner| whole(pixels * corner));
        let stage = stage.unwrap_or_else(|| main_stage(&info, zoom));
        let target = place(layout, stage, zoom * size, zoom * unit * MARGIN, orbit);
        let (moves, shows) = ctx.data_mut(|data| {
            let trip = data.get_temp_mut_or_default::<Trip>(trip_id);
            trip.step(at, target, stage.corner)
        });
        if moves {
            // This also asks for the pass that finds out whether the window got there.
            let points = Pos2::from(target.map(|pixel| pixel as f32 / pixels));
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(points));
        }
        if !is_there {
            // Windows does not let a hidden window paint, so the app has to.
            ctx.request_repaint_of(ctx.parent_viewport_id());
        }
        if shows {
            paint(ctx, id, Pos2::ZERO + Vec2::splat(MARGIN * unit));
        }
    });
    raise(ctx, id);
}

/// The main monitor, as a window on it sees it.
fn main_stage(info: &ViewportInfo, zoom: f32) -> Stage {
    let scale = info.native_pixels_per_point.unwrap_or(1.0);
    let size = info.monitor_size.filter(|size| size.min_elem() > 0.0);
    Stage {
        corner: MAIN_CORNER,
        size: whole(zoom * scale * size.unwrap_or(USUAL_SCREEN)),
        scale,
    }
}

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

fn whole(place: Vec2) -> [i32; 2] {
    [place.x.round() as i32, place.y.round() as i32]
}

/// The way of the window to its place. All places are physical pixels of the desktop.
#[derive(Clone, Copy, Debug, Default)]
struct Trip {
    /// Where it was sent last.
    target: [i32; 2],
    /// How often it was sent there and did not arrive.
    tries: u32,
    /// The corner of the monitor on which it has arrived.
    arrived: Option<[i32; 2]>,
}

impl Trip {
    /// Whether the window has to move from where it is to `target`, and whether it may be seen
    /// where it is. `stage` is the corner of the monitor.
    fn step(&mut self, at: Option<[i32; 2]>, target: [i32; 2], stage: [i32; 2]) -> (bool, bool) {
        if self.target != target || at == Some(target) {
            self.target = target;
            self.tries = 0;
        }
        let moves = at != Some(target) && self.tries < TRIES;
        self.tries += u32::from(moves);
        if !moves || at.is_none() {
            // It is there, something keeps it away, or the system does not tell. Better a HUD at
            // another place than none.
            self.arrived = Some(stage);
        }
        // On the same monitor, the HUD is seen moving while the user drags it in the editor.
        (moves, self.arrived == Some(stage))
    }
}

/// The clock of the pixel orbit. It goes on from the system time and not from the start of the app,
/// or a HUD that only shows for a few minutes at a time would never leave its first places.
fn clock(ctx: &Context) -> Duration {
    let running = ctx.input(|i| i.time);
    let start = ctx.data_mut(|data| {
        *data.get_temp_mut_or_insert_with(clock_id(), || {
            let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
            now.unwrap_or_default().as_secs_f64() - running
        })
    });
    Duration::from_secs_f64((start + running).max(0.0))
}

fn clock_id() -> Id {
    window_id().0.with("start of the clock")
}

fn window_id() -> ViewportId {
    ViewportId::from_hash_of("RustCapX HUD")
}

/// Size in points of the monitor the HUD is on: the `stage` or, without one, that of its window.
/// While there is no HUD, that of the app's.
fn screen(ctx: &Context, stage: Option<Stage>) -> Vec2 {
    if let Some(stage) = stage {
        return stage.extent() / (ctx.zoom_factor() * stage.scale);
    }
    ctx.input(|i| {
        let hud = i.raw.viewports.get(&window_id());
        hud.and_then(|info| info.monitor_size)
            .or(i.viewport().monitor_size)
    })
    .filter(|size| size.min_elem() > 0.0)
    .unwrap_or(USUAL_SCREEN)
}

/// Lifts the HUD once more, a second after the user has left the app for a game.
///
/// A game that makes its window topmost when it gets the focus would otherwise cover the HUD. The
/// only way to raise a window without focusing it is to change its level.
fn raise(ctx: &Context, id: ViewportId) {
    let last_focus = id.0.with("last focus of the app");
    let (focused, now) = ctx.input(|i| (i.focused, i.time));
    if focused {
        ctx.data_mut(|data| data.insert_temp(last_focus, now));
        return;
    }
    let Some(left) = ctx.data(|data| data.get_temp::<f64>(last_focus)) else {
        return;
    };
    let wait = left + 1.0 - now;
    if wait > 0.0 {
        ctx.request_repaint_after(Duration::from_secs_f64(wait));
        return;
    }
    ctx.data_mut(|data| data.remove::<f64>(last_focus));
    for level in [WindowLevel::Normal, WindowLevel::AlwaysOnTop] {
        ctx.send_viewport_cmd_to(id, ViewportCommand::WindowLevel(level));
    }
}

#[cfg(test)]
mod tests {
    use super::layout::{Anchor, Metric, Preset};
    use super::monitors::Monitor;
    use super::monitors::simulated::{connect, monitor};
    use super::orbit::PixelOrbit;
    use super::*;
    use eframe::egui::{
        CentralPanel, Event, FullOutput, Modifiers, PointerButton, RawInput, Rect, Shape, pos2,
    };
    use std::cell::RefCell;
    use std::rc::Rc;

    fn readout() -> Readout {
        Readout {
            fps: Some(144.0),
            p1: Some(118.0),
            gpu_c: Some(64.0),
            intervals_ms: vec![6.9; 300],
            elapsed_s: 12.0,
            recording: true,
            ..Default::default()
        }
    }

    /// A HUD window at `corner` of a 1080p monitor.
    fn window_at(corner: Pos2) -> ViewportInfo {
        ViewportInfo {
            monitor_size: Some(vec2(1920.0, 1080.0)),
            outer_rect: Some(Rect::from_min_size(corner, vec2(200.0, 140.0))),
            ..Default::default()
        }
    }

    /// What a pass did with the window it showed.
    struct Pass {
        builder: ViewportBuilder,
        painted: bool,
        /// Where it sent the window, in points.
        sent: Option<Pos2>,
    }

    /// Runs one pass of an app that shows the HUD, whose window has this state before the pass.
    fn pass(
        ctx: &Context,
        input: RawInput,
        layout: &Layout,
        window: Option<ViewportInfo>,
    ) -> Option<Pass> {
        run(ctx, input, window, |ctx| show(ctx, layout, &readout())).0
    }

    /// The same for anything that shows a window. Also returns what the app itself put out.
    fn run(
        ctx: &Context,
        mut input: RawInput,
        window: Option<ViewportInfo>,
        show: impl Fn(&Context),
    ) -> (Option<Pass>, FullOutput) {
        // A new window starts in the corner of the main monitor.
        let info = window.clone().unwrap_or_else(|| window_at(Pos2::ZERO));
        let seen = Rc::new(RefCell::new(None));
        let record = Rc::clone(&seen);
        Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let painted = render(ctx, viewport.ids.this, info.clone(), |ctx| {
                (viewport.viewport_ui_cb)(ctx);
            });
            *record.borrow_mut() = Some((viewport.builder.clone(), painted));
        });
        if let Some(window) = window {
            input.viewports.insert(window_id(), window);
        }
        let output = ctx.run(input, show);
        let pass = seen.take().map(|(builder, painted)| Pass {
            builder,
            painted,
            sent: sent(&output).last().copied(),
        });
        (pass, output)
    }

    /// Runs the pass of a window in this state. Returns whether it painted anything.
    fn render(
        ctx: &Context,
        id: ViewportId,
        info: ViewportInfo,
        show: impl FnMut(&Context),
    ) -> bool {
        let mut input = RawInput {
            viewport_id: id,
            ..Default::default()
        };
        input.viewports.insert(id, info);
        !ctx.run(input, show).shapes.is_empty()
    }

    /// Where a pass sent the window of the HUD, in points.
    fn sent(output: &FullOutput) -> Vec<Pos2> {
        let hud = output.viewport_output.get(&window_id());
        let commands = hud.into_iter().flat_map(|hud| &hud.commands);
        let places = commands.filter_map(|command| match command {
            ViewportCommand::OuterPosition(place) => Some(*place),
            _ => None,
        });
        places.collect()
    }

    fn native() -> Context {
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        ctx
    }

    fn at(seconds: f64) -> RawInput {
        RawInput {
            time: Some(seconds),
            ..Default::default()
        }
    }

    /// A zoomed app that has been running since the clock of the pixel orbit was at 0.
    fn zoomed(zoom: f32) -> Context {
        let ctx = native();
        ctx.data_mut(|data| data.insert_temp(clock_id(), 0.0_f64));
        ctx.set_zoom_factor(zoom);
        // The zoom counts from the next pass on.
        let _ = ctx.run(at(0.0), |_| {});
        ctx
    }

    /// Where a window goes at a time on that clock, in physical pixels. Its monitor has a scale of
    /// its own.
    fn corner_at(ctx: &Context, scale: f32, seconds: f64, show: impl Fn(&Context)) -> Vec2 {
        let pixels = ctx.zoom_factor() * scale;
        let window = ViewportInfo {
            native_pixels_per_point: Some(scale),
            monitor_size: Some(vec2(2560.0, 1440.0) / pixels),
            ..window_at(pos2(50.0, 50.0))
        };
        let (pass, _) = run(ctx, at(seconds), Some(window), show);
        pixels * pass.unwrap().sent.unwrap().to_vec2()
    }

    /// The window of the HUD on a [`Desk`].
    #[derive(Clone, Default)]
    struct Native {
        /// Its top left corner in physical pixels. `None` while there is no window.
        corner: Option<[i32; 2]>,
        /// In points.
        size: Vec2,
        is_minimized: bool,
        /// What the app knows about it, which is from before its last move.
        info: Option<ViewportInfo>,
        /// Where it was in the last pass, unless it was hidden.
        visible_at: Option<[i32; 2]>,
        /// The same, but only if there was something in it.
        seen_at: Option<[i32; 2]>,
    }

    impl Native {
        /// The window as eframe describes it.
        fn describe(&self, stages: &[Stage], zoom: f32) -> ViewportInfo {
            let corner = self.corner.unwrap();
            let stage = under(stages, corner);
            let pixels = zoom * stage.scale;
            let place = Pos2::from(corner.map(|pixel| pixel as f32 / pixels));
            let rect = Rect::from_min_size(place, self.size);
            ViewportInfo {
                native_pixels_per_point: Some(stage.scale),
                monitor_size: Some(stage.extent() / pixels),
                outer_rect: (!self.is_minimized).then_some(rect),
                minimized: Some(self.is_minimized),
                ..Default::default()
            }
        }
    }

    /// The monitor a window with this corner is on. Its transparent edge can lie beside that.
    fn under(stages: &[Stage], corner: [i32; 2]) -> Stage {
        let is_on = |stage: &&Stage| {
            let is_within = |axis: usize| {
                let inside = corner[axis] + 10 - stage.corner[axis];
                (0..stage.size[axis]).contains(&inside)
            };
            is_within(0) && is_within(1)
        };
        // Windows takes the nearest monitor for a window outside of all. Here, any will do.
        *stages.iter().find(is_on).unwrap_or(&stages[0])
    }

    /// An app that shows a HUD on a desktop, and what eframe and Windows do with its window.
    struct Desk {
        ctx: Context,
        stages: Vec<Stage>,
        seconds: f64,
        window: Rc<RefCell<Native>>,
        /// Whether something keeps the window where it is.
        is_stuck: bool,
    }

    impl Desk {
        fn new(zoom: f32, monitors: &[Monitor]) -> Self {
            let mut desk = Self {
                ctx: zoomed(zoom),
                stages: Vec::new(),
                seconds: 1.0,
                window: Rc::default(),
                is_stuck: false,
            };
            desk.connect(monitors);
            desk
        }

        fn connect(&mut self, monitors: &[Monitor]) {
            connect(&self.ctx, monitors);
            self.stages = monitors.iter().map(|monitor| monitor.stage).collect();
        }

        /// Runs a pass, a tenth of a second after the last one. Returns how often it sent the
        /// window somewhere.
        fn pass(&mut self, show: impl Fn(&Context)) -> usize {
            let (stages, window) = (self.stages.clone(), Rc::clone(&self.window));
            Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
                let info = {
                    let mut window = window.borrow_mut();
                    // eframe only looks at the position of a new window, and converts it with a
                    // scale that nobody knows by then. Only this one is the same at every scale.
                    assert_eq!(viewport.builder.position, Some(Pos2::ZERO));
                    window.corner = window.corner.or(Some([0, 0]));
                    window.size = viewport.builder.inner_size.unwrap();
                    window.describe(&stages, ctx.zoom_factor())
                };
                window.borrow_mut().info = Some(info.clone());
                let painted = render(ctx, viewport.ids.this, info, |ctx| {
                    (viewport.viewport_ui_cb)(ctx);
                });
                let mut window = window.borrow_mut();
                let is_visible = viewport.builder.visible != Some(false);
                window.visible_at = window.corner.filter(|_| is_visible);
                window.seen_at = window.visible_at.filter(|_| painted);
            });

            self.seconds += 0.1;
            let mut input = at(self.seconds);
            let info = self.window.borrow().info.clone();
            if let Some(info) = info {
                input.viewports.insert(window_id(), info);
            }
            let output = self.ctx.run(input, show);

            let mut window = self.window.borrow_mut();
            if !output.viewport_output.contains_key(&window_id()) {
                // The app did not show it, so eframe closes it.
                *window = Native::default();
            }
            let places = sent(&output);
            for place in &places {
                if let Some(corner) = window.corner.filter(|_| !self.is_stuck) {
                    // The scale is that of the monitor the window comes from.
                    let pixels = self.ctx.zoom_factor() * under(&self.stages, corner).scale;
                    window.corner = Some(whole(pixels * place.to_vec2()));
                }
            }
            places.len()
        }

        /// Shows the HUD for two seconds. Returns where it is in the end.
        fn settle(&mut self, layout: &Layout) -> [i32; 2] {
            for _ in 0..20 {
                self.pass(|ctx| show(ctx, layout, &readout()));
            }
            let window = self.window.borrow();
            assert_eq!(window.seen_at, window.corner);
            window.corner.expect("a window")
        }
    }

    fn on(monitor: &Monitor) -> Layout {
        Layout {
            monitor: Some(monitor.choice()),
            ..Default::default()
        }
    }

    #[test]
    fn the_window_floats_above_the_game_and_never_takes_its_input() {
        let pass = pass(&native(), RawInput::default(), &Layout::default(), None).unwrap();
        let window = pass.builder;
        assert_eq!(window.window_level, Some(WindowLevel::AlwaysOnTop));
        assert_eq!(window.mouse_passthrough, Some(true));
        assert_eq!(window.transparent, Some(true));
        assert_eq!(window.decorations, Some(false));
        assert_eq!(window.active, Some(false));
        assert_eq!(window.taskbar, Some(false));
    }

    #[test]
    fn the_hud_appears_only_once_its_window_is_in_place() {
        let ctx = native();
        let mut layout = Layout::default();
        layout.hang_at(layout::Anchor::BottomRight);
        let run = |window| pass(&ctx, RawInput::default(), &layout, window).unwrap();

        let new = run(None);
        assert_eq!(new.builder.position, Some(Pos2::ZERO));
        // It has seen how large the monitor is and moves after this pass.
        let place = new.sent.unwrap();
        let end = place + new.builder.inner_size.unwrap();
        assert!(end.distance(pos2(1920.0 - 14.0, 1080.0 - 14.0)) < 0.1);
        assert!(!new.painted);

        let settled = run(Some(window_at(place)));
        assert_eq!(settled.sent, None);
        assert!(settled.painted);
    }

    #[test]
    fn a_hud_right_in_the_corner_does_not_wait_for_a_move() {
        // A window next to the corner may round to it, so it is there from the beginning.
        for scale in [0.9, 1.0, 1.1] {
            let layout = Layout {
                scale,
                offset: [2.0, 2.0],
                ..Default::default()
            };
            let new = pass(&native(), RawInput::default(), &layout, None).unwrap();
            assert!(new.painted && new.sent.is_none(), "{scale}");
        }
    }

    #[test]
    fn the_hud_goes_to_the_chosen_monitor_and_is_seen_nowhere_else() {
        let main = monitor("Main", [0, 0], [2560, 1440], 1.25);
        for (corner, size, scale) in [
            // To the left and a little higher, above, to the right, and below.
            ([-3840, -300], [3840, 2160], 1.5),
            ([300, -1440], [3440, 1440], 1.0),
            ([2560, 200], [1920, 1080], 1.0),
            ([-100, 1440], [2880, 1800], 2.0),
        ] {
            let other = monitor("Other", corner, size, scale);
            for zoom in [1.0, 1.2] {
                let mut desk = Desk::new(zoom, &[main.clone(), other.clone()]);
                for anchor in Anchor::ALL {
                    let mut layout = on(&other);
                    layout.hang_at(anchor);
                    *desk.window.borrow_mut() = Native::default();
                    let (mut visible, mut seen) = (Vec::new(), Vec::new());
                    for _ in 0..5 {
                        desk.pass(|ctx| show(ctx, &layout, &readout()));
                        visible.extend(desk.window.borrow().visible_at);
                        seen.extend(desk.window.borrow().seen_at);
                    }
                    // It moves after the first pass and paints in the second one. Then it shows.
                    let window = desk.window.borrow();
                    let place = window.corner.unwrap();
                    assert_eq!(visible, [place; 3], "{anchor:?} at {corner:?}");
                    assert_eq!(seen, visible);

                    // 16 logical pixels from the edges, of which the window takes 2.
                    let gap = 14.0 * scale;
                    for axis in 0..2 {
                        let before = (place[axis] - corner[axis]) as f32;
                        let length = zoom * scale * window.size[axis];
                        let after = size[axis] as f32 - before - length;
                        let factor = anchor.factor()[axis];
                        let error = if factor == 0.0 {
                            before - gap
                        } else if factor == 1.0 {
                            after - gap
                        } else {
                            before - after
                        };
                        assert!(error.abs() < 1.1, "{anchor:?} at {corner:?}: {error}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_hud_waits_on_the_main_monitor_while_its_own_is_disconnected() {
        let main = monitor("Main", [0, 0], [2560, 1440], 1.0);
        let mut other = monitor("Other", [-1920, 0], [1920, 1080], 1.5);
        let layout = on(&other);
        let mut desk = Desk::new(1.0, &[main.clone(), other.clone()]);
        assert_eq!(desk.settle(&layout), [-1920 + 21, 21]);

        // Windows moves the window to another monitor and minimizes it.
        desk.connect(std::slice::from_ref(&main));
        desk.window.borrow_mut().corner = Some([640, 360]);
        desk.window.borrow_mut().is_minimized = true;
        assert_eq!(desk.settle(&layout), [14, 14]);

        // The monitor is back, now at the other side.
        other.stage.corner = [2560, 0];
        desk.connect(&[main, other]);
        assert_eq!(desk.settle(&layout), [2560 + 21, 21]);
    }

    #[test]
    fn a_hud_at_rest_notices_that_its_monitor_is_gone_or_back() {
        let main = monitor("Main", [0, 0], [1920, 1080], 1.0);
        let ctx = zoomed(1.0);
        connect(&ctx, &[main]);
        let layout = on(&monitor("Other", [1920, 0], [1920, 1080], 1.0));
        let mut delay = Duration::ZERO;
        // It takes a few passes until the window shows and everything is at rest.
        for second in 0..5 {
            let window = Some(window_at(pos2(14.0, 14.0)));
            let show = |ctx: &Context| show(ctx, &layout, &readout());
            let (pass, output) = run(&ctx, at(f64::from(second)), window, show);
            assert!(pass.unwrap().painted);
            delay = output.viewport_output[&ViewportId::ROOT].repaint_delay;
        }
        assert!(!delay.is_zero() && delay <= monitors::INTERVAL, "{delay:?}");
    }

    #[test]
    fn choosing_the_monitor_the_hud_is_on_does_not_hide_it() {
        let main = monitor("Main", [0, 0], [1920, 1080], 1.0);
        let mut desk = Desk::new(1.0, std::slice::from_ref(&main));
        for layout in [Layout::default(), on(&main), Layout::default()] {
            assert_eq!(desk.settle(&layout), [14, 14]);
            desk.pass(|ctx| show(ctx, &on(&main), &readout()));
            assert_eq!(desk.window.borrow().seen_at, Some([14, 14]));
        }
    }

    #[test]
    fn without_a_choice_the_hud_returns_to_the_main_monitor() {
        let main = monitor("Main", [0, 0], [1920, 1080], 1.0);
        // So large that its size leads from the corner of the main monitor back to itself.
        let other = monitor("Other", [1920, 0], [3840, 2160], 1.0);
        let mut layout = on(&other);
        layout.hang_at(Anchor::BottomRight);
        let mut desk = Desk::new(1.0, &[main, other]);
        let [x, y] = desk.settle(&layout);
        layout.monitor = None;
        assert_eq!(desk.settle(&layout), [x - 3840, y - 1080]);
    }

    #[test]
    fn a_window_that_was_moved_goes_back_and_one_that_is_held_shows_where_it_is() {
        let main = monitor("Main", [0, 0], [1920, 1080], 1.0);
        let layout = Layout::default();
        let mut desk = Desk::new(1.0, std::slice::from_ref(&main));
        assert_eq!(desk.settle(&layout), [14, 14]);
        desk.window.borrow_mut().corner = Some([300, 200]);
        assert_eq!(desk.settle(&layout), [14, 14]);

        desk.is_stuck = true;
        desk.window.borrow_mut().corner = Some([300, 200]);
        let mut count = 0;
        for _ in 0..20 {
            count += desk.pass(|ctx| show(ctx, &layout, &readout()));
        }
        assert_eq!(count, TRIES as usize);
        assert_eq!(desk.window.borrow().seen_at, Some([300, 200]));

        // A new window that never gets to its place, on either monitor.
        let other = monitor("Other", [1920, 0], [1920, 1080], 1.5);
        for layout in [Layout::default(), on(&other)] {
            let mut desk = Desk::new(1.0, &[main.clone(), other.clone()]);
            desk.is_stuck = true;
            assert_eq!(desk.settle(&layout), [0, 0]);
        }
    }

    #[test]
    fn where_the_system_tells_no_places_the_hud_shows_at_once() {
        let ctx = native();
        let window = ViewportInfo {
            outer_rect: None,
            ..window_at(Pos2::ZERO)
        };
        for count in 0..2 * TRIES {
            let window = Some(window.clone());
            let pass = pass(&ctx, RawInput::default(), &Layout::default(), window).unwrap();
            assert!(pass.painted);
            // It may have arrived long ago, so there is an end to it.
            assert_eq!(pass.sent.is_some(), count < TRIES, "{count}");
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
        let main = monitor("Main", [0, 0], [3840, 2160], 1.0);
        let small = monitor("Small", [-640, 0], [640, 360], 1.25);
        let layout = on(&small);
        let mut desk = Desk::new(1.2, &[main, small]);
        for _ in 0..4 {
            desk.pass(|ctx| show_template(ctx, &layout, &readout(), &design, 3.0));
        }
        let window = desk.window.borrow();
        assert_eq!(window.seen_at, window.corner);
        let width = 1.2 * 1.25 * window.size.x;
        assert!((width - 640.0).abs() < 0.5, "{width}");
        // It takes the whole width, up to the main monitor and not a pixel further.
        let [x, y] = window.corner.unwrap();
        assert_eq!(x, -640);
        assert!((0..40).contains(&y), "{y}");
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
    fn zooming_the_app_does_not_resize_the_hud() {
        let sizes = [1.0, 1.5].map(|zoom| {
            let ctx = native();
            ctx.set_zoom_factor(zoom);
            let pass = pass(&ctx, RawInput::default(), &Layout::default(), None).unwrap();
            // In points, of which the zoomed app has fewer to a pixel.
            zoom * pass.builder.inner_size.unwrap()
        });
        assert!((sizes[0] - sizes[1]).length() < 0.01, "{sizes:?}");
    }

    #[test]
    fn the_pixel_orbit_moves_the_window_inward_one_pixel_at_a_time() {
        for (scale, zoom) in [(1.0, 1.0), (1.25, 1.0), (1.5, 1.2)] {
            // On the main monitor and on one to the left of it, a little higher.
            let other = Stage {
                corner: [-2560, -400],
                size: [2560, 1440],
                scale,
            };
            let places = [None, Some(other)].into_iter();
            for (stage, anchor) in places.flat_map(|stage| Anchor::ALL.map(|a| (stage, a))) {
                let ctx = zoomed(zoom);
                let corner = |layout: &Layout, seconds: f64| {
                    corner_at(&ctx, scale, seconds, |ctx| {
                        let size = vec2(200.0, 140.0);
                        window(ctx, layout, stage, size, 1.0, |_, _, _| {});
                    })
                };
                let mut layout = Layout::default();
                layout.hang_at(anchor);
                let rest = corner(&layout, 0.0).round();
                layout.pixel_orbit = PixelOrbit {
                    enabled: true,
                    interval_s: 10,
                    radius_px: 2,
                };
                let mut last = Vec2::ZERO;
                // Far enough to turn around at both ends.
                for step in 0..18 {
                    let place = corner(&layout, 10.0 * f64::from(step));
                    let exact = anchor.inward() * (place - rest);
                    let moved = exact.round();
                    assert!((moved - exact).length() < 0.01, "{anchor:?} {exact:?}");
                    assert!(moved.min_elem() >= 0.0 && moved.max_elem() <= 2.0);
                    let way = (moved - last).abs();
                    let expected = if step == 0 { 0.0 } else { 1.0 };
                    assert_eq!(way.x + way.y, expected, "{anchor:?} {step}");
                    last = moved;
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
        for is_design in [false, true] {
            let corner = |enabled: bool, seconds: f64| {
                let mut layout = Layout::default();
                layout.hang_at(Anchor::BottomRight);
                layout.pixel_orbit.enabled = enabled;
                corner_at(&zoomed(1.0), 1.5, seconds, |ctx| {
                    if is_design {
                        show_template(ctx, &layout, &readout(), &design, 1.0);
                    } else {
                        show(ctx, &layout, &readout());
                    }
                })
            };
            // After eight intervals of three minutes the HUD is in the second row of its path.
            let moved = corner(false, 0.0).round() - corner(true, 8.0 * 180.0);
            assert!((moved - vec2(5.0, 1.0)).length() < 0.01, "{moved:?}");
        }
    }

    #[test]
    fn a_hud_at_rest_is_repainted_when_the_pixel_orbit_moves_it() {
        let delay = |enabled: bool| {
            let ctx = zoomed(1.0);
            let mut layout = Layout::default();
            layout.pixel_orbit.enabled = enabled;
            let window = Some(window_at(pos2(14.0, 14.0)));
            let show = |ctx: &Context| show(ctx, &layout, &readout());
            let (_, output) = run(&ctx, at(100.0), window, show);
            output.viewport_output[&ViewportId::ROOT].repaint_delay
        };
        assert!(delay(false) > Duration::from_secs(3600));
        // 80 of the 180 seconds are left.
        let delay = delay(true).as_secs_f64();
        assert!((79.0..=80.0).contains(&delay), "{delay}");
    }

    #[test]
    fn without_windows_or_metrics_there_is_no_hud() {
        let embedded = Context::default();
        let input = RawInput::default();
        assert!(pass(&embedded, input, &Layout::default(), None).is_none());

        let mut empty = Layout::default();
        for item in &mut empty.items {
            item.show = false;
        }
        assert!(pass(&native(), RawInput::default(), &empty, None).is_none());
    }

    #[test]
    fn the_hud_is_raised_once_after_the_app_loses_the_focus() {
        let ctx = native();
        let raised = |focused, time| {
            let input = RawInput {
                focused,
                ..at(time)
            };
            let window = Some(window_at(pos2(14.0, 14.0)));
            let show = |ctx: &Context| show(ctx, &Layout::default(), &readout());
            let (_, output) = run(&ctx, input, window, show);
            let commands = &output.viewport_output[&window_id()].commands;
            commands.contains(&ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop))
        };
        assert!(!raised(true, 1.0));
        assert!(!raised(false, 1.5));
        assert!(raised(false, 2.1));
        assert!(!raised(false, 9.0));
    }

    #[test]
    fn opening_the_editor_changes_nothing() {
        for preset in Preset::ALL {
            let mut layout = Layout::default();
            preset.apply(&mut layout);
            // Some with everything that is optional.
            let is_full = matches!(preset, Preset::Minimal | Preset::Strip);
            let other = monitor("Other", [-2560, 0], [2560, 1440], 1.0);
            layout.monitor = is_full.then(|| other.choice());
            layout.pixel_orbit.enabled = is_full;
            for item in &mut layout.items {
                item.show |= is_full && item.metric == Metric::History;
            }
            let before = layout.clone();
            for width in [340.0, 760.0, 1100.0] {
                let ctx = Context::default();
                for readout in [readout(), Readout::default()] {
                    let input = RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 900.0))),
                        ..Default::default()
                    };
                    let output = ctx.run(input, |ctx| {
                        CentralPanel::default().show(ctx, |ui| editor(ui, &mut layout, &readout));
                    });
                    assert!(!output.shapes.is_empty());
                    assert_eq!(layout, before, "{preset:?} at {width}");
                }
            }
        }
    }

    #[test]
    fn the_editor_repairs_a_damaged_layout() {
        let mut layout = Layout::default();
        layout.items.truncate(1);
        layout.scale = 1000.0;
        let ctx = Context::default();
        let _ = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| editor(ui, &mut layout, &readout()));
        });
        assert_eq!(layout.items.len(), Metric::ALL.len());
        assert_eq!(layout.scale, 3.0);
    }

    /// Shows the whole editor once and returns the place of every text on it.
    fn edit(ctx: &Context, layout: &mut Layout, events: Vec<Event>) -> Vec<(String, Pos2)> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100.0, 2000.0))),
            events,
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| editor(ui, layout, &readout()));
        });
        let texts = output.shapes.iter().filter_map(|clipped| {
            let Shape::Text(text) = &clipped.shape else {
                return None;
            };
            let place = clipped.shape.visual_bounding_rect().center();
            Some((text.galley.text().to_owned(), place))
        });
        texts.collect()
    }

    /// Presses and releases the primary button on a text of the editor.
    fn click(ctx: &Context, layout: &mut Layout, wanted: &str) {
        let texts = edit(ctx, layout, vec![]);
        let found = texts.into_iter().find(|(text, _)| text == wanted);
        let (_, pos) = found.unwrap_or_else(|| panic!("{wanted} is not in the editor"));
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        edit(ctx, layout, vec![Event::PointerMoved(pos), button(true)]);
        edit(ctx, layout, vec![button(false)]);
    }

    #[test]
    fn the_pixel_orbit_and_the_run_history_are_turned_on_in_the_editor() {
        let ctx = Context::default();
        let mut layout = Layout::default();
        let shows = |layout: &mut Layout, wanted: &str| {
            let texts = edit(&ctx, layout, vec![]);
            texts.iter().any(|(text, _)| text == wanted)
        };
        assert!(!shows(&mut layout, "Interval") && !shows(&mut layout, "Range"));
        click(&ctx, &mut layout, "OLED pixel orbit");
        assert!(shows(&mut layout, "Interval") && shows(&mut layout, "Range"));

        assert!(shows(&mut layout, "The run history is hidden."));
        // The first of two places with this text is the switch in the list of metrics.
        click(&ctx, &mut layout, "Run history");
        assert!(!shows(&mut layout, "The run history is hidden."));

        let mut expected = Layout::default();
        expected.pixel_orbit.enabled = true;
        for item in &mut expected.items {
            item.show |= item.metric == Metric::History;
        }
        assert_eq!(layout, expected);
    }

    #[test]
    fn the_monitor_is_chosen_from_a_list_that_is_only_filled_when_it_opens() {
        let ctx = Context::default();
        let mut layout = Layout::default();
        // No monitors are connected yet, so looking for them would fail.
        edit(&ctx, &mut layout, vec![]);

        let main = monitor("DELL U2720Q", [0, 0], [3840, 2160], 1.5);
        let other = monitor("LG ULTRAGEAR", [-2560, 300], [2560, 1440], 1.0);
        connect(&ctx, &[main.clone(), other.clone()]);
        click(&ctx, &mut layout, "Main monitor");
        // The list finds its size in its first pass and is only seen after that.
        edit(&ctx, &mut layout, vec![]);
        assert_eq!(layout, Layout::default());
        click(&ctx, &mut layout, "LG ULTRAGEAR  ·  2560 × 1440  ·  left");
        assert_eq!(layout, on(&other));

        // It is gone when someone looks the next time.
        connect(&ctx, std::slice::from_ref(&main));
        let _ = ctx.run(at(10.0), |ctx| {
            Monitors::look(ctx);
        });
        let texts = edit(&ctx, &mut layout, vec![]);
        let shows = |wanted: &str| texts.iter().any(|(text, _)| text == wanted);
        assert!(shows("LG ULTRAGEAR (not connected)"));
        assert!(shows("Main monitor"));
        assert_eq!(layout, on(&other));

        click(&ctx, &mut layout, "LG ULTRAGEAR (not connected)");
        edit(&ctx, &mut layout, vec![]);
        click(&ctx, &mut layout, "DELL U2720Q  ·  3840 × 2160  ·  main");
        assert_eq!(layout, on(&main));
    }
}
