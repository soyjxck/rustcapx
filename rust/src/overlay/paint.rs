//! A HUD display list. Desktop previews, the compositor and the host SDK all pass
//! through this same font atlas, image cache and tessellator. No window is required.

use super::fonts::{self, SystemFont};
use emath::{Align2, Rangef};
use epaint::mutex::RwLock;
use epaint::textures::{TextureOptions, TexturesDelta};
use epaint::{
    ClippedPrimitive, ClippedShape, Color32, ColorImage, CornerRadius, FontId, Fonts, FontsView,
    Galley, Pos2, Rect, RectShape, Shape, Stroke, StrokeKind, Tessellator, TextureHandle,
    TextureId, TextureManager, pos2,
};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

pub(crate) struct Artboard {
    fonts: RefCell<Fonts>,
    /// Those of Windows among them.
    fallback: Vec<SystemFont>,
    textures: Arc<RwLock<TextureManager>>,
    graph_top: Cell<f32>,
}

impl Default for Artboard {
    fn default() -> Self {
        Self::new(4096)
    }
}

impl Artboard {
    pub(crate) fn new(max_side: usize) -> Self {
        let mut fonts = Fonts::new(max_side, Default::default(), Default::default());
        let mut textures = TextureManager::default();
        // Shapes without an image use the white texel at the atlas origin.
        let atlas = fonts.font_image_delta().expect("fresh font atlas");
        let id = textures.alloc("HUD glyphs".into(), atlas.image, atlas.options);
        debug_assert_eq!(id, TextureId::default());
        Self {
            fonts: RefCell::new(fonts),
            fallback: Vec::new(),
            textures: Arc::new(RwLock::new(textures)),
            graph_top: Cell::default(),
        }
    }

    /// Takes characters that the built-in fonts lack from these. They stay for a design that needs
    /// none, which looks the same with them.
    pub(crate) fn use_fonts(&mut self, fallback: &[SystemFont]) {
        if fallback.is_empty() || fonts::names(fallback).eq(fonts::names(&self.fallback)) {
            return;
        }
        // The next pass hands over the new atlas as a whole.
        let known = self.fonts.get_mut();
        *known = Fonts::new(
            known.max_texture_side(),
            Default::default(),
            fonts::definitions(fallback),
        );
        self.fallback = fallback.to_vec();
    }

    pub(crate) fn draw(&self, density: f32, clip: Rect, paint: impl FnOnce(&Painter<'_>)) -> Frame {
        let side = self.fonts.borrow().max_texture_side();
        self.fonts.borrow_mut().begin_pass(side, Default::default());
        let shapes = RefCell::new(Vec::new());
        paint(&Painter {
            board: self,
            density,
            clip,
            shapes: &shapes,
        });
        let mut fonts = self.fonts.borrow_mut();
        if let Some(delta) = fonts.font_image_delta() {
            self.textures.write().set(TextureId::default(), delta);
        }
        let atlas = fonts.texture_atlas();
        let shapes = shapes.into_inner();
        #[cfg(test)]
        let original = shapes.clone();
        let primitives = Tessellator::new(
            density,
            Default::default(),
            atlas.size(),
            atlas.prepared_discs(),
        )
        .tessellate_shapes(shapes);
        Frame {
            #[cfg(test)]
            shapes: original,
            primitives,
            pixels_per_point: density,
            textures_delta: self.textures.write().take_delta(),
        }
    }
}

pub(crate) struct Frame {
    #[cfg(test)]
    pub(crate) shapes: Vec<ClippedShape>,
    pub(crate) primitives: Vec<ClippedPrimitive>,
    pub(crate) pixels_per_point: f32,
    pub(crate) textures_delta: TexturesDelta,
}

/// An item inherits the intersection of its ancestors' clips. All items in a frame
/// share one ordered list, even when a dashboard embeds charts or pictures.
#[derive(Clone, Copy)]
pub(crate) struct Painter<'a> {
    board: &'a Artboard,
    density: f32,
    clip: Rect,
    shapes: &'a RefCell<Vec<ClippedShape>>,
}

impl Painter<'_> {
    pub fn pixels_per_point(&self) -> f32 {
        self.density
    }

    pub fn clip_rect(&self) -> Rect {
        self.clip
    }

    pub fn with_clip_rect(&self, rect: Rect) -> Self {
        Self {
            clip: self.clip.intersect(rect),
            ..*self
        }
    }

    pub fn graph_top(&self) -> &Cell<f32> {
        &self.board.graph_top
    }

    pub fn fonts_mut<T>(&self, measure: impl FnOnce(&mut FontsView<'_>) -> T) -> T {
        measure(
            &mut self
                .board
                .fonts
                .borrow_mut()
                .with_pixels_per_point(self.density),
        )
    }

    pub fn tex_manager(&self) -> Arc<RwLock<TextureManager>> {
        Arc::clone(&self.board.textures)
    }

    pub fn max_texture_side(&self) -> usize {
        self.board.fonts.borrow().max_texture_side()
    }

    pub fn load_texture(
        &self,
        name: &str,
        image: Arc<ColorImage>,
        options: TextureOptions,
    ) -> TextureHandle {
        let id = self
            .board
            .textures
            .write()
            .alloc(name.into(), image.into(), options);
        TextureHandle::new(self.tex_manager(), id)
    }

    pub fn add(&self, shape: impl Into<Shape>) {
        self.shapes.borrow_mut().push(ClippedShape {
            clip_rect: self.clip,
            shape: shape.into(),
        });
    }

    pub fn extend(&self, shapes: impl IntoIterator<Item = Shape>) {
        for shape in shapes {
            self.add(shape);
        }
    }

    pub fn image(&self, texture: TextureId, rect: Rect, uv: Rect, tint: Color32) {
        self.add(Shape::image(texture, rect, uv, tint));
    }

    pub fn rect(
        &self,
        rect: Rect,
        radius: impl Into<CornerRadius>,
        fill: Color32,
        stroke: Stroke,
        kind: StrokeKind,
    ) {
        self.add(RectShape::new(rect, radius, fill, stroke, kind));
    }

    pub fn rect_filled(&self, rect: Rect, radius: impl Into<CornerRadius>, fill: Color32) {
        self.add(Shape::rect_filled(rect, radius, fill));
    }

    pub fn rect_stroke(
        &self,
        rect: Rect,
        radius: impl Into<CornerRadius>,
        stroke: Stroke,
        kind: StrokeKind,
    ) {
        self.add(Shape::rect_stroke(rect, radius, stroke, kind));
    }

    pub fn circle_filled(&self, center: Pos2, radius: f32, fill: Color32) {
        self.add(Shape::circle_filled(center, radius, fill));
    }

    pub fn circle_stroke(&self, center: Pos2, radius: f32, stroke: Stroke) {
        self.add(Shape::circle_stroke(center, radius, stroke));
    }

    pub fn line_segment(&self, points: [Pos2; 2], stroke: Stroke) {
        self.add(Shape::line_segment(points, stroke));
    }

    pub fn hline(&self, x: impl Into<Rangef>, y: f32, stroke: Stroke) {
        let x = x.into();
        self.line_segment([pos2(x.min, y), pos2(x.max, y)], stroke);
    }

    pub fn line(&self, points: Vec<Pos2>, stroke: Stroke) {
        self.add(Shape::line(points, stroke));
    }

    pub fn layout_no_wrap(&self, text: String, font: FontId, color: Color32) -> Arc<Galley> {
        self.fonts_mut(|fonts| fonts.layout_no_wrap(text, font, color))
    }

    pub fn text(&self, at: Pos2, align: Align2, text: &str, font: FontId, color: Color32) {
        self.add(self.fonts_mut(|fonts| Shape::text(fonts, at, align, text, font, color)));
    }

    pub fn galley(&self, pos: Pos2, galley: Arc<Galley>, color: Color32) {
        self.add(Shape::galley(pos, galley, color));
    }

    pub fn galley_with_override_text_color(&self, pos: Pos2, galley: Arc<Galley>, color: Color32) {
        self.add(Shape::galley_with_override_text_color(pos, galley, color));
    }
}
