//! The HUD as a picture in memory, for an app or game that draws it into its own frames.
//!
//! The desktop gives the HUD a window of its own above the game. For an embedded
//! overlay, [`HostHud`] paints the same HUD in memory. The host puts the
//! picture over its finished frame right before it presents it. The HUD is then a part of the frame
//! and shows in every window mode.
//!
//! The program has to do this itself. [`HostHud::render`] fills a buffer on the CPU when it is
//! called, and nothing else happens here: no game is looked for or loaded into, and no window,
//! thread or graphics device is created.
//!
//! # Compositing
//!
//! A [`HudFrame`] is 8-bit RGBA with premultiplied alpha. Its colors are sRGB and blend as they
//! are, without being decoded first:
//!
//! ```text
//! frame = picture + frame * (1 - alpha of the picture)
//! ```
//!
//! - In a graphics API, these are the blend factors `ONE` and `INV_SRC_ALPHA` (in Vulkan
//!   `ONE_MINUS_SRC_ALPHA`) for color and alpha alike. The texture is `R8G8B8A8_UNORM`, and the
//!   view of the render target is no `_SRGB` format either. Otherwise the GPU blends decoded
//!   colors, and the panel and the edges of the text get other shades.
//! - A frame in linear light or HDR needs converted colors: divide them by alpha where that is not
//!   0, decode them, scale them to the brightness of the interface and multiply them by alpha
//!   again.
//! - Text is only sharp on whole pixels and at the size of the picture. The outermost pixels are
//!   transparent, so a linear filter finds no hard edge there.
//! - Rows follow each other without padding. Where an API wants them aligned, as Direct3D 12 does
//!   to 256 bytes, copy them one by one.
//! - The place is up to the program. Monitor, anchor, offset and pixel orbit of a [`Layout`] only
//!   move the window of the HUD.
//! - At a scale of 100 %, a logical pixel of the layout is a pixel of the picture. The scale of the
//!   monitor plays no part, unlike for the window: where that is 150 %, the picture takes a layout
//!   at 150 % to get as large.
//!
//! # Cost
//!
//! Draw the texture in every frame, but render a new picture only when there are new readings. A
//! few times a second is enough for numbers that someone has to read. The picture keeps its size
//! unless the layout changes or a number needs more room than usual, so the texture can stay and
//! take the next one.
//!
//! `render` returns when the picture is complete. To keep that time out of the frame, call it on
//! another thread: a [`HostHud`] can move there, and its pixels are plain bytes. The more pixels,
//! the longer it takes, and at 200 % there are four times as many as at 100 %. Keep one [`HostHud`]
//! and not one per picture, because it holds on to the fonts, the glyphs and the memory that the
//! first call has to set up.
//!
//! No reading or layout makes the picture larger than 8192 pixels on a side or than a 4K screen in
//! all, which takes 32 MiB. [`HostHud::render`] fails instead. Of [`Readout::intervals_ms`], the
//! HUD shows up to 240 of the latest frames and the mean of the last half second. A longer history
//! is of no use.
#![forbid(unsafe_code)]

use super::hud::Hud;
use super::layout::Metric;
use super::paint::{Artboard, Painter};
use super::software::Renderer;
use super::{HudMode, Layout, MARGIN, Readout};
use anyhow::{Result, ensure};
use epaint::{Color32, Pos2, Rect, Vec2};

/// The longest side of a picture in pixels. Any desktop GPU has textures of this size.
const MAX_SIDE: u32 = 8192;
/// The most pixels of a picture: those of a 4K screen.
const MAX_PIXELS: u32 = 3840 * 2160;

/// Paints the HUD into memory, one picture after the other.
///
/// ```
/// use rustcapx::overlay::{Layout, Readout, host::HostHud};
///
/// let mut hud = HostHud::default();
/// let readout = Readout {
///     fps: Some(143.6),
///     ..Default::default()
/// };
/// let frame = hud.render(&Layout::default(), &readout)?;
/// // Here the program copies the pixels into a texture of this size.
/// assert_eq!(frame.pixels.len(), 4 * (frame.width * frame.height) as usize);
/// # Ok::<(), anyhow::Error>(())
/// ```
#[derive(Default)]
pub struct HostHud {
    /// `None` before the first picture and after one that was given up halfway.
    engine: Option<Engine>,
}

/// A HUD artboard and the renderer that follows its textures. Neither is of use without the other.
#[derive(Default)]
struct Engine {
    cells: Vec<(Metric, Rect)>,
    board: Artboard,
    renderer: Renderer,
}

/// A picture of the HUD. The next one takes its memory.
#[derive(Clone, Copy, Debug)]
pub struct HudFrame<'a> {
    /// In pixels, like the height. Both are 0 if the layout shows no metric.
    pub width: u32,
    pub height: u32,
    /// Four bytes per pixel, red, green, blue and alpha, row by row from the top. The colors are
    /// premultiplied: none is larger than its alpha.
    pub pixels: &'a [u8],
}

impl HostHud {
    /// Hit regions in the last rendered bitmap, in physical pixels. Imported templates
    /// have no individually draggable metrics.
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn cells(&self) -> &[(Metric, Rect)] {
        self.engine
            .as_ref()
            .map_or(&[], |engine| engine.cells.as_slice())
    }

    /// How many times over the last picture was painted.
    #[cfg(test)]
    pub(crate) fn layers(&self) -> f64 {
        let engine = self.engine.as_ref();
        engine.map_or(0.0, |engine| engine.renderer.layers())
    }

    /// Paints the readings as the layout arranges them. Values of the layout that are out of range
    /// count as the nearest ones inside.
    ///
    /// Fails if the picture would exceed the limits of this [module](self). The next call is not
    /// affected by that.
    pub fn render(&mut self, layout: &Layout, readout: &Readout) -> Result<HudFrame<'_>> {
        self.render_at(layout, readout, 1.0, None, HudMode::Live)
    }

    /// Render a layout or a tile template at a monitor's physical pixels per logical pixel.
    /// For example, use 1.5 at 150% display scaling. This is independent of layout and template
    /// scales. The replay label, if requested, occupies its own strip above the content.
    pub fn render_at(
        &mut self,
        layout: &Layout,
        readout: &Readout,
        density: f32,
        design: Option<(&crate::templates::Template, f32)>,
        mode: HudMode,
    ) -> Result<HudFrame<'_>> {
        if let Some(engine) = &mut self.engine {
            engine.cells.clear();
        }
        ensure!(
            density.is_finite() && density > 0.0,
            "Invalid HUD pixel density"
        );
        let layout = layout.normalized();
        let design =
            design.map(|(template, scale)| (template, crate::templates::normalized_scale(scale)));
        // Only a pass that came to its end puts the engine back. After an error or a panic in
        // between, the atlas and its textures may not agree any more, and the next call takes new ones.
        let mut engine = self.engine.take().unwrap_or_default();
        if let Some((template, _)) = design {
            engine.board.use_fonts(template.fonts());
        }
        let mut size = [0, 0];
        let clip = Rect::from_min_size(Pos2::ZERO, Vec2::splat(MAX_SIDE as f32 / density));
        let output = engine.board.draw(density, clip, |painter| {
            size = paint(
                painter,
                &layout,
                readout,
                density,
                design,
                mode,
                &mut engine.cells,
            )
        });
        let is_allowed = is_within_limits(size);
        if is_allowed {
            engine.renderer.paint(output, size, Color32::TRANSPARENT)?;
        } else {
            engine.renderer.skip(output)?;
        }
        let engine = self.engine.insert(engine);

        let [width, height] = size;
        ensure!(
            is_allowed,
            "The HUD would take {width} x {height} pixels. \
             The limits are {MAX_SIDE} on a side and {MAX_PIXELS} in all."
        );
        Ok(HudFrame {
            width,
            height,
            pixels: engine.renderer.pixels().as_flattened(),
        })
    }
}

pub(super) fn margin_pixels(unit: f32, density: f32) -> f32 {
    (MARGIN * unit * density).ceil()
}

/// Paints the HUD and returns the size of its picture in pixels. One beyond the
/// limits is not painted, and one of a layout without metrics has no pixels.
fn paint(
    painter: &Painter,
    layout: &Layout,
    readout: &Readout,
    density: f32,
    design: Option<(&crate::templates::Template, f32)>,
    mode: HudMode,
    cells: &mut Vec<(Metric, Rect)>,
) -> [u32; 2] {
    let bounds = |size: Vec2, unit: f32| {
        let margin = margin_pixels(unit, density);
        let extent = mode.bounds(size * unit) * density + Vec2::splat(2.0 * margin);
        let pixels = [extent.x, extent.y].map(|side| side.ceil() as u32);
        let origin = Pos2::ZERO + Vec2::splat(margin / density);
        (pixels, origin)
    };
    if let Some((design, unit)) = design {
        let (size, origin) = bounds(design.size(), unit);
        if is_within_limits(size) {
            let origin = mode.paint(painter, origin, 1.);
            design.draw(painter, origin, readout, unit);
        }
        return size;
    }
    let Some(hud) = Hud::new(painter, layout, readout) else {
        return [0, 0];
    };
    let unit = layout.scale;
    // In whole pixels, so that rounding the panel to pixels never makes its border narrower.
    let (size, origin) = bounds(hud.size, unit);
    if is_within_limits(size) {
        let origin = mode.paint(painter, origin, 1.);
        hud.paint(painter, origin, unit, layout, readout);
        let pixel = |p: Pos2| (origin + p.to_vec2() * unit) * density;
        cells.extend(
            hud.cells.into_iter().map(|(metric, rect)| {
                (metric, Rect::from_min_max(pixel(rect.min), pixel(rect.max)))
            }),
        );
    }
    size
}

pub(super) fn is_within_limits([width, height]: [u32; 2]) -> bool {
    width.max(height) <= MAX_SIDE && width * height <= MAX_PIXELS
}

#[cfg(test)]
mod tests {
    use super::super::layout::{MINT, Preset};
    use super::*;

    fn readout() -> Readout {
        Readout {
            fps: Some(143.6),
            p1: Some(97.2),
            gpu_w: Some(212.4),
            gpu_c: Some(64.0),
            gpu_pct: Some(98.7),
            cpu_pct: Some(7.0),
            intervals_ms: vec![7.0; 240],
            elapsed_s: 75.0,
            recording: true,
            ..Default::default()
        }
    }

    fn layout(preset: Preset, scale: f32) -> Layout {
        let mut layout = Layout {
            scale,
            ..Default::default()
        };
        preset.apply(&mut layout);
        layout
    }

    /// The pixels of a picture, each on its own.
    fn colors(frame: HudFrame<'_>) -> &[[u8; 4]] {
        let (colors, rest) = frame.pixels.as_chunks::<4>();
        assert!(rest.is_empty());
        assert_eq!(colors.len(), (frame.width * frame.height) as usize);
        colors
    }

    /// The color of a frame rate where a digit covers the whole pixel.
    fn mint() -> [u8; 4] {
        let [r, g, b] = MINT.0;
        [r, g, b, 255]
    }

    #[test]
    fn replay_banner_survives_dashboard_changes_and_leaves_live_pixels_alone() {
        let mut hud = HostHud::default();
        let layout = Layout::default();
        let values = readout();
        #[cfg(all(windows, feature = "desktop"))]
        let dashboard = crate::desktop::Dashboard::Display.template().unwrap();
        #[cfg(not(all(windows, feature = "desktop")))]
        let dashboard = crate::templates::read(
            &include_bytes!("../../../fixtures/synthetic/layouts/strip.json")[..],
        )
        .unwrap();
        for design in [None, Some((&dashboard, 0.5))] {
            for density in [1.0, 1.25, 1.5, 2.0] {
                let frame = hud
                    .render_at(&layout, &values, density, design, HudMode::Live)
                    .unwrap();
                let (width, height) = (frame.width, frame.height);
                let reference = frame.pixels.to_vec();
                let replay = hud
                    .render_at(&layout, &values, density, design, HudMode::Replay)
                    .unwrap();
                let extra = (density * HudMode::Replay.label().y) as u32;
                assert_eq!((replay.width, replay.height), (width, height + extra));
                let pixels = colors(replay);
                let top = &pixels[..(extra * width) as usize];
                assert!(
                    top.iter()
                        .filter(|c| **c == Color32::WHITE.to_array())
                        .count()
                        > 200
                );
                assert!(
                    pixels
                        .chunks_exact(width as usize)
                        .all(|r| r[0] == [0; 4] && r.last() == Some(&[0; 4]))
                );
                let body = pixels[(extra * width) as usize..].as_flattened();
                assert!(body == reference, "Changed the dashboard at {density}x");
                let live = hud
                    .render_at(&layout, &values, density, design, HudMode::Live)
                    .unwrap();
                assert!(
                    live.pixels == reference,
                    "Replay leaked into the next live frame"
                );
            }
        }
    }

    #[test]
    fn only_visible_metrics_have_hit_regions_even_after_a_mode_or_template_change() {
        let mut hud = HostHud::default();
        let values = readout();
        let layout = layout(Preset::Minimal, 1.5);
        let density = 1.25;
        hud.render_at(&layout, &values, density, None, HudMode::Live)
            .unwrap();
        let live = hud.cells().to_vec();
        assert!(!live.is_empty());
        hud.render_at(&layout, &values, density, None, HudMode::Replay)
            .unwrap();
        let banner = Vec2::new(0., HudMode::Replay.label().y * density);
        assert_eq!(hud.cells().len(), live.len());
        for ((metric, rect), (after, moved)) in live.iter().zip(hud.cells()) {
            assert_eq!(metric, after);
            assert!((rect.min + banner - moved.min).length() < 0.001);
            assert!((rect.max + banner - moved.max).length() < 0.001);
        }
        let template = crate::templates::read(
            &include_bytes!("../../../fixtures/synthetic/layouts/strip.json")[..],
        )
        .unwrap();
        hud.render_at(
            &layout,
            &values,
            density,
            Some((&template, 1.)),
            HudMode::Live,
        )
        .unwrap();
        assert!(hud.cells().is_empty());
        hud.render(&layout, &values).unwrap();
        assert!(!hud.cells().is_empty());
        assert!(
            hud.render_at(&layout, &values, f32::NAN, None, HudMode::Live)
                .is_err()
        );
        assert!(hud.cells().is_empty());
    }

    #[test]
    fn switching_monitor_density_preserves_the_panel_alpha_and_clear_border() {
        let mut hud = HostHud::default();
        let layout = Layout::default();
        let values = readout();
        let reference = hud.render(&layout, &values).unwrap();
        let original = (reference.width, reference.height);
        let mut scaled = None;
        for density in [1.25, 1.5, 1.0, 1.25] {
            let frame = hud
                .render_at(&layout, &values, density, None, HudMode::Live)
                .unwrap();
            let pixels = colors(frame);
            let width = frame.width as usize;
            assert!(
                pixels
                    .chunks_exact(width)
                    .all(|row| row[0] == [0; 4] && row[width - 1] == [0; 4])
            );
            assert!(pixels.iter().filter(|p| p[3] == 214).count() > pixels.len() / 2);
            assert!(pixels.contains(&mint()));
            if density == 1.0 {
                assert_eq!((frame.width, frame.height), original);
            } else {
                assert!(frame.width > original.0 && frame.height > original.1);
            }
            if density == 1.25 {
                assert_eq!(
                    *scaled.get_or_insert((frame.width, frame.height)),
                    (frame.width, frame.height)
                );
            }
        }
        for density in [0., -1., f32::INFINITY, f32::NAN] {
            assert!(
                hud.render_at(&layout, &values, density, None, HudMode::Live)
                    .is_err()
            );
        }
    }

    #[cfg(all(windows, feature = "desktop"))]
    #[test]
    fn a_dashboard_replaces_the_editor_and_renders_at_the_monitors_density() {
        use crate::desktop::Dashboard;
        let mut hud = HostHud::default();
        let layout = Layout::default();
        let values = readout();
        for page in [
            Dashboard::Pacing,
            Dashboard::Display,
            Dashboard::Cooling,
            Dashboard::Processors,
        ] {
            let template = page.template().unwrap();
            let frame = hud
                .render_at(
                    &layout,
                    &values,
                    1.25,
                    Some((&template, 0.8)),
                    HudMode::Live,
                )
                .unwrap();
            let size = template.size();
            assert_eq!(
                [frame.width, frame.height],
                [size.x as u32 + 4, size.y as u32 + 4]
            );
            let pixels = colors(frame);
            assert_eq!(pixels[0], [0; 4]);
            assert_eq!(pixels.last(), Some(&[0; 4]));
            assert!(pixels.iter().all(|&[r, g, b, a]| r.max(g).max(b) <= a));
            assert!(pixels.iter().filter(|p| p[3] > 0).count() > pixels.len() / 3);
        }
        let editor = hud.render(&layout, &values).unwrap();
        assert!(colors(editor).contains(&mint()));
    }

    #[test]
    fn embedded_png_stays_even_when_reduced_to_one_ninth_in_a_real_hud() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use serde_json::json;

        // Sampling one texel per output pixel would leave alternating black and white columns.
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 72, 36);
            encoder.set_color(png::ColorType::Grayscale);
            let mut writer = encoder.write_header().unwrap();
            writer
                .write_image_data(&[0, 255].repeat(72 * 36 / 2))
                .unwrap();
            writer.finish().unwrap();
        }
        let doc = json!({
            "version": 1, "name": "Stripes",
            "root": {
                "type": "panel", "layout": "canvas", "background": false, "padding": 0,
                "width": 32, "height": 16,
                "children": [{
                    "type": "image", "fit": "stretch", "width": 8, "height": 4,
                    "dataUri": format!("data:image/png;base64,{}", STANDARD.encode(png))
                }]
            }
        });
        let template = crate::templates::read(doc.to_string().as_bytes()).unwrap();
        assert!(template.warnings.is_empty());
        let mut hud = HostHud::default();
        for density in [1.0, 2.0, 1.0] {
            let frame = hud
                .render_at(
                    &Layout::default(),
                    &readout(),
                    density,
                    Some((&template, 1.0)),
                    HudMode::Live,
                )
                .unwrap();
            let visible: Vec<_> = colors(frame)
                .iter()
                .filter(|c| c[3] != 0)
                .copied()
                .collect();
            assert_eq!(visible.len(), 32 * density as usize * density as usize);
            assert!(visible.iter().all(|c| *c == [128, 128, 128, 255]));
        }
    }

    #[test]
    fn pictures_are_premultiplied_and_end_in_transparent_pixels() {
        let mut hud = HostHud::default();
        for preset in Preset::ALL {
            for scale in [0.5, 0.9, 1.25, 2.0] {
                let frame = hud.render(&layout(preset, scale), &readout()).unwrap();
                let width = frame.width as usize;
                let colors = colors(frame);
                assert!(
                    colors.iter().all(|[r, g, b, a]| r.max(g).max(b) <= a),
                    "{preset:?} at {scale}"
                );

                let rows: Vec<_> = colors.chunks_exact(width).collect();
                let sides = rows.iter().flat_map(|row| [row[0], row[width - 1]]);
                let (top, bottom) = (rows[0], rows[rows.len() - 1]);
                let mut edge = top.iter().chain(bottom).copied().chain(sides);
                assert!(edge.all(|color| color == [0; 4]), "{preset:?} at {scale}");
            }
        }
    }

    #[test]
    fn the_panel_lets_the_frame_below_it_through() {
        let mut hud = HostHud::default();
        let frame = hud.render(&Layout::default(), &readout()).unwrap();
        let (width, height) = (frame.width as usize, frame.height as usize);
        let colors = colors(frame);
        // From an edge to the padding of the panel: nothing for two pixels, the outline in white at
        // 8.4 % and the panel in #0D1118 at 84 %, each multiplied by its alpha.
        let panel = [11, 14, 20, 214];
        let expected = [[0; 4], [0; 4], [21; 4], panel, panel];
        let steps = [0, 1, 2, 3, 7];
        let across = steps.map(|x| colors[height / 2 * width + x]);
        let down = steps.map(|y| colors[y * width + width / 2]);
        assert_eq!(across, expected);
        assert_eq!(down, expected);
    }

    #[test]
    fn without_a_panel_only_text_and_its_outline_are_left() {
        let mut layout = layout(Preset::Minimal, 2.0);
        layout.panel_opacity = 0.0;
        let mut hud = HostHud::default();
        let colors = colors(hud.render(&layout, &readout()).unwrap());
        assert!(colors.contains(&mint()));
        let is_outline = |&[r, g, b, a]: &[u8; 4]| [r, g, b] == [0; 3] && a > 100;
        assert!(colors.iter().any(is_outline));
        let clear = colors.iter().filter(|color| **color == [0; 4]).count();
        assert!(2 * clear > colors.len(), "{clear} of {}", colors.len());
    }

    #[test]
    fn a_new_reading_changes_the_picture_but_not_its_size_or_memory() {
        let layout = layout(Preset::Minimal, 2.0);
        let mut hud = HostHud::default();
        let mut paint = |fps| {
            let readout = Readout {
                fps,
                ..Default::default()
            };
            let frame = hud.render(&layout, &readout).unwrap();
            let place = (frame.width, frame.height, frame.pixels.as_ptr());
            (place, colors(frame).to_vec())
        };
        let (place, first) = paint(Some(143.6));
        assert!(first.contains(&mint()));
        // A missing reading is no number in the color of one.
        for (fps, is_number) in [(Some(61.0), true), (None, false)] {
            let (other_place, other) = paint(fps);
            assert_eq!(other_place, place);
            assert!(other != first, "{fps:?}");
            assert_eq!(other.contains(&mint()), is_number, "{fps:?}");
        }
        // Nothing of the pictures in between is left.
        assert!(paint(Some(143.6)) == (place, first));
    }

    #[test]
    fn a_layout_without_metrics_makes_an_empty_picture() {
        let mut hud = HostHud::default();
        let mut layout = Layout::default();
        assert!(hud.render(&layout, &readout()).unwrap().width > 0);
        for item in &mut layout.items {
            item.show = false;
        }
        let frame = hud.render(&layout, &readout()).unwrap();
        assert_eq!((frame.width, frame.height), (0, 0));
        assert!(frame.pixels.is_empty());
    }

    #[test]
    fn a_picture_beyond_the_limits_is_an_error_and_the_next_one_is_as_usual() {
        // Numbers of 309 digits, side by side.
        let absurd = Readout {
            fps: Some(f64::MAX),
            p1: Some(f64::MAX),
            ..readout()
        };
        let mut hud = HostHud::default();
        let result = hud.render(&layout(Preset::Strip, 3.0), &absurd);
        let error = result.err().unwrap().to_string();
        assert!(error.contains("8192"), "{error}");

        // That was the first pass, in which the renderer loads its fonts. They still arrived.
        assert!(hud.engine.is_some());
        let layout = Layout::default();
        let frame = hud.render(&layout, &readout()).unwrap();
        let mut new = HostHud::default();
        let expected = new.render(&layout, &readout()).unwrap();
        assert_eq!(frame.width, expected.width);
        assert!(frame.pixels == expected.pixels);
    }

    #[test]
    fn the_limits_hold_for_each_side_and_for_all_pixels() {
        for size in [[0, 0], [MAX_SIDE, 1], [3840, 2160], [2160, 3840]] {
            assert!(is_within_limits(size), "{size:?}");
        }
        for size in [[MAX_SIDE + 1, 1], [1, u32::MAX], [3841, 2160]] {
            assert!(!is_within_limits(size), "{size:?}");
        }
    }

    #[test]
    fn no_layout_comes_near_the_most_that_a_picture_may_be_painted_over() {
        use super::super::layout::{Arrangement, GraphStyle};
        let mut hud = HostHud::default();
        let mut most = 0_f64;
        for preset in Preset::ALL {
            for arrangement in [Arrangement::List, Arrangement::Tiles, Arrangement::Strip] {
                for style in [GraphStyle::Line, GraphStyle::Area, GraphStyle::Bars] {
                    // Without a panel, every text and line has an outline.
                    let mut layout = layout(preset, 1.5);
                    layout.arrangement = arrangement;
                    layout.graph.style = style;
                    layout.panel_opacity = 0.0;
                    hud.render(&layout, &readout()).unwrap();
                    most = most.max(hud.layers());
                }
            }
        }
        assert!((1.0..5.0).contains(&most), "{most}");
    }

    #[test]
    fn a_host_may_paint_on_a_thread_of_its_own() {
        let mut hud = HostHud::default();
        let paint = move || hud.render(&Layout::default(), &readout()).is_ok();
        assert!(std::thread::spawn(paint).join().unwrap());
    }
}
