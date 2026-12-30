//! Shows charts without a window, so that tests can feed them input and look at what they paint.

use egui::epaint::Primitive;
use egui::{
    CentralPanel, Color32, Context, Event, Frame, Modifiers, PointerButton, Pos2, RawInput, Rect,
    Shape, Theme, Ui, Vec2, pos2, vec2,
};

use crate::palette::{Palette, for_context};

/// A page with one area on it, whose top left corner is the origin.
///
/// egui decides what the pointer is over from the page before, so a chart has to be shown once
/// before it reacts to input.
pub(super) struct Stage {
    ctx: Context,
    size: Vec2,
    time: f64,
}

impl Stage {
    /// A page in dark mode.
    pub(super) fn new(width: f32, height: f32) -> Self {
        let mut stage = Self {
            ctx: Context::default(),
            size: vec2(width, height),
            time: 1.0,
        };
        stage.set_theme(Theme::Dark);
        stage
    }

    pub(super) fn resize(&mut self, width: f32, height: f32) {
        self.size = vec2(width, height);
    }

    /// Changes the mode of the page, from the next time it is shown.
    pub(super) fn set_theme(&mut self, theme: Theme) {
        self.ctx.set_theme(theme);
    }

    /// The colors of the page in its mode.
    pub(super) fn palette(&self) -> &'static Palette {
        for_context(&self.ctx)
    }

    /// Shows the page once, a sixtieth of a second after the last time, and returns what was
    /// painted on it. Fails if anything would reach the screen without a proper position.
    pub(super) fn show(
        &mut self,
        events: Vec<Event>,
        mut content: impl FnMut(&mut Ui),
    ) -> Vec<Shape> {
        self.time += 1.0 / 60.0;
        let size = self.size;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(2000.0, 2000.0))),
            time: Some(self.time),
            events,
            ..RawInput::default()
        };
        let output = self.ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                ui.allocate_ui(size, &mut content);
            });
        });

        let shapes = output
            .shapes
            .iter()
            .map(|clipped| clipped.shape.clone())
            .collect();
        for clipped in self.ctx.tessellate(output.shapes, output.pixels_per_point) {
            if let Primitive::Mesh(mesh) = clipped.primitive {
                let is_placed = mesh.vertices.iter().all(|vertex| vertex.pos.is_finite());
                assert!(is_placed, "a vertex without a position on {size:?}");
            }
        }
        shapes
    }
}

/// The pointer moves to a place.
pub(super) fn moved(x: f32, y: f32) -> Event {
    Event::PointerMoved(pos2(x, y))
}

/// The primary button goes down or up at a place.
pub(super) fn button(x: f32, y: f32, pressed: bool) -> Event {
    Event::PointerButton {
        pos: pos2(x, y),
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// Every text that was painted.
pub(super) fn texts(shapes: &[Shape]) -> Vec<String> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

/// The color of every text that was painted.
pub(super) fn inks(shapes: &[Shape]) -> Vec<Color32> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Text(text) => Some(&text.galley.job.sections),
            _ => None,
        })
        .flatten()
        .map(|section| section.format.color)
        .collect()
}
