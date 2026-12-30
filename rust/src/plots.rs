//! Charts for the desktop interface, painted with egui's [`Painter`](egui::Painter) alone.
//!
//! A chart takes the width it is offered and brings no card, title or background: those belong to
//! the page. It is painted for the light or the dark mode of that page, but a color that comes with
//! the data stays as it is. No data, values that are all equal and a column only a few points wide
//! are ordinary input here.

mod bars;
mod canvas;
mod scale;
mod timeline;

#[cfg(test)]
mod headless;

pub use bars::{comparison, distribution};
pub use timeline::timeline;
pub(crate) use timeline::{FrameView, frame_times};

use crate::palette::{Palette, for_painter};

/// Pacing and timer bars have different horizontal scales (frames and grouped
/// releases), but use exactly the same vertical labels as an analysis plot.
pub(crate) fn milliseconds_grid(
    painter: &egui::Painter,
    chart: egui::Rect,
    maximum: f64,
) -> egui::Rect {
    let palette = for_painter(painter);
    let canvas = canvas::Canvas::new(painter, palette, chart, (0., maximum), "ms");
    canvas.paint_grid(painter);
    canvas.plot
}

/// Whether a palette puts dark ink on a light surface.
fn is_light(palette: &Palette) -> bool {
    palette.panel.intensity() > palette.text.intensity()
}

#[cfg(test)]
mod tests {
    use egui::{Color32, Theme};

    use super::headless::{Stage, inks, moved};
    use super::*;
    use crate::model::Window;

    #[test]
    fn every_text_follows_a_switch_between_dark_and_light() {
        const HEIGHT: f32 = 120.0;
        let color = Color32::from_rgb(20, 120, 200);
        let mut selection = Some(Window {
            start_s: 1.0,
            end_s: 2.0,
        });
        let mut stage = Stage::new(600.0, 5.0 * HEIGHT);
        // There and back on the same page: text laid out for one mode must not stay in the other.
        for theme in [Theme::Dark, Theme::Light, Theme::Dark] {
            stage.set_theme(theme);
            let palette = stage.palette();
            assert_eq!(is_light(palette), theme == Theme::Light);
            // The pointer visits every chart, because a tooltip has texts of its own.
            for chart in 0..5_u8 {
                let pointer = moved(300.0, (f32::from(chart) + 0.5) * HEIGHT);
                let shapes = stage.show(vec![pointer], |ui| {
                    let samples = [(0.0, 8.0), (4.0, 9.0)];
                    timeline(ui, "full", &samples, "ms", color, HEIGHT, &mut selection);
                    timeline(ui, "empty", &[], "ms", color, HEIGHT, &mut None);
                    distribution(ui, &[(8.0, 8.5, 3), (8.5, 9.0, 1)], color, HEIGHT);
                    comparison(ui, &[("Run", 120.0, 90.0)], HEIGHT);
                    let (_, chart) = canvas::reserve(ui, HEIGHT);
                    milliseconds_grid(ui.painter(), chart, 20.0);
                });
                let inks = inks(&shapes);
                for expected in [palette.text, palette.muted] {
                    assert!(inks.contains(&expected), "{theme:?}: {inks:?}");
                }
                let is_known = |ink: &Color32| [palette.text, palette.muted].contains(ink);
                assert!(inks.iter().all(is_known), "{theme:?}: {inks:?}");
            }
        }
    }
}
