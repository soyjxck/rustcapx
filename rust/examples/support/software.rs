//! Renders egui frames into PNG files on the CPU: no window, no GPU, no extra threads.
//!
//! For examples only; include it with `#[path = "support/software.rs"] mod software;`.
//!
//! [`Renderer`] computes the pixels. egui's time advances by pass instead of by clock, so the same
//! UI always gives the same image.

use anyhow::{Context as _, Result, ensure};
use egui::{Color32, Pos2, RawInput, Rect};
use rustcapx::overlay::software::Renderer;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

/// Windows, grids and scroll areas take their sizes from the pass before.
const PASSES: u32 = 3;

/// egui's time between two passes: longer than its animations, so the image shows none halfway.
const PASS_SECONDS: f32 = 1.0;

/// Pixels that no shape covers: eframe's default clear color as an opaque window shows it.
const BACKGROUND: Color32 = Color32::from_rgb(8, 8, 8);

/// Writes what `draw` shows in a window of `size` pixels, at one pixel per point, to a PNG file.
///
/// `draw` runs at least three times, because layout settles over several passes. Every call of
/// `render` starts with a new egui context, so `draw` has to set up fonts and style each time.
///
/// With debug assertions egui itself paints orange "Unaligned" marks into some layouts. Turn off
/// `style.debug.show_unaligned` or use a release build to see what users see.
///
/// Fails if the frame holds a paint callback, which needs a GPU, or if the file cannot be written.
pub fn render(path: &Path, size: [u32; 2], mut draw: impl FnMut(&egui::Context)) -> Result<()> {
    ensure!(
        !size.contains(&0),
        "cannot draw an image of {size:?} pixels"
    );
    let ctx = egui::Context::default();
    let mut renderer = Renderer::default();
    for pass in 1..PASSES {
        renderer.skip(ctx.run(input(&ctx, size, pass), &mut draw))?;
    }
    let output = ctx.run(input(&ctx, size, PASSES), &mut draw);
    renderer.paint(&ctx, output, size, BACKGROUND)?;
    save(path, size, renderer.pixels())
}

/// The input of one pass. Without a scale from the window, egui uses one pixel per point.
fn input(ctx: &egui::Context, [width, height]: [u32; 2], pass: u32) -> RawInput {
    // Points only differ from pixels if `draw` sets a zoom factor.
    let points = egui::vec2(width as f32, height as f32) / ctx.zoom_factor();
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, points)),
        time: Some(f64::from(pass) * f64::from(PASS_SECONDS)),
        predicted_dt: PASS_SECONDS,
        ..Default::default()
    }
}

/// The background is opaque and so is every pixel, so the file needs no alpha.
fn save(path: &Path, [width, height]: [u32; 2], pixels: &[[u8; 4]]) -> Result<()> {
    let pixels: Vec<[u8; 3]> = pixels.iter().map(|&[r, g, b, _]| [r, g, b]).collect();
    let file = File::create(path).with_context(|| format!("cannot create {}", path.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(pixels.as_flattened())?;
    writer.finish()?;
    Ok(())
}
