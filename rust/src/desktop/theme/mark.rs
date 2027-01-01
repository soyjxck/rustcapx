//! The RustCapX mark: an R cut into five scan lines. Its strokes have the uneven
//! lengths of the bars in a frame time comparison, and the leg takes the second series color.
use crate::palette::for_painter;
use egui::{Painter, Pos2, Rect, pos2};

/// Paint the mark about `height` tall, with the middle of its left edge at `at`.
/// Every edge lies on a physical pixel, whatever the display scale.
pub(super) fn paint(painter: &Painter, at: Pos2, height: f32) {
    let pal = for_painter(painter);
    let scale = painter.pixels_per_point();
    // Five bars of two thirds of the pitch and the four gaps between them.
    let pitch = (height * scale * 3. / 14.).round().max(3.);
    for ([x0, y0, x1, y1], leg) in crate::icon::strokes(at.x * scale, at.y * scale, pitch) {
        let rect = Rect::from_min_max(pos2(x0, y0) / scale, pos2(x1, y1) / scale);
        painter.rect_filled(rect, 1, if leg { pal.alternate } else { pal.trace });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, RawInput, Shape, ViewportId};

    #[test]
    fn every_edge_lies_on_a_physical_pixel_at_common_display_scales() {
        let pal = &crate::palette::DARK;
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            let ctx = Context::default();
            let mut input = RawInput::default();
            input
                .viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    paint(ui.painter(), pos2(21.3, 47.9), 24.);
                });
            });
            let bars = output.shapes.iter().filter_map(|s| match &s.shape {
                Shape::Rect(bar) if bar.fill == pal.trace || bar.fill == pal.alternate => {
                    Some(bar.rect)
                }
                _ => None,
            });
            let bars: Vec<_> = bars.collect();
            assert_eq!(bars.len(), 8);
            let edges = bars
                .iter()
                .flat_map(|r| [r.left(), r.right(), r.top(), r.bottom()]);
            for px in edges.map(|edge| edge * scale) {
                assert!((px - px.round()).abs() < 0.01, "{scale}: {bars:?}");
            }
            let size = bars
                .iter()
                .fold(Rect::NOTHING, |all, r| all.union(*r))
                .size();
            assert!((18.0..24.0).contains(&size.x), "{scale}: {size}");
            assert!((21.0..27.0).contains(&size.y), "{scale}: {size}");
        }
    }
}
