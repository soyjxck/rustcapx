//! Rasterize clipped HUD meshes on the CPU. Texture and vertex colors are
//! multiplied and blended in gamma space with premultiplied alpha. Clip
//! rectangles round to whole pixels. Triangles use the top-left fill rule.
#![forbid(unsafe_code)]

use super::paint::Frame;
use anyhow::{Context as _, Result, bail, ensure};
use epaint::textures::{TextureFilter, TextureOptions, TextureWrapMode};
use epaint::{
    Color32, ColorImage, ImageData, ImageDelta, Mesh, Primitive, Rect, TextureId, Vertex,
};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

/// Vertices snap to 1/256 pixel, as on GPUs. With integer positions the edge tests are exact.
const SUBPIXELS: i64 = 256;

/// How far from the origin a vertex may be, in pixels. epaint draws infinite rectangles out to
/// 1e7, where the edge tests would overflow.
const GUARD_BAND: f32 = 1e6;

/// How many times over a frame may cover its picture, so that no design can keep the thread busy for
/// long. Ordinary ones stay below five.
const MAX_LAYERS: usize = 16;
/// A smaller picture takes next to no time, however often it is covered.
const SMALL_PICTURE: usize = 256 * 256;

/// Paints frames of one epaint context into a picture, whose memory it keeps.
///
/// epaint only tells what changed in its textures since the frame before. So every frame of the
/// context has to pass through here, painted or skipped, and after an error both start over.
#[derive(Default)]
pub struct Renderer {
    textures: HashMap<TextureId, Texture>,
    canvas: Canvas,
}

impl Renderer {
    /// Paints a frame onto `size` pixels of `background`.
    ///
    /// Fails if the frame holds a paint callback, which needs a GPU, if it covers the picture too
    /// often, or if its textures do not follow from the frames before.
    pub fn paint(&mut self, output: Frame, size: [u32; 2], background: Color32) -> Result<()> {
        self.load(output.textures_delta.set)?;
        self.canvas.clear(size, background);
        let scale = output.pixels_per_point;
        for clipped in output.primitives {
            let Primitive::Mesh(mesh) = clipped.primitive else {
                bail!("the frame holds a paint callback, which needs a GPU");
            };
            let texture = self
                .textures
                .get(&mesh.texture_id)
                .with_context(|| format!("texture {:?} was never loaded", mesh.texture_id))?;
            self.canvas.paint(&mesh, texture, clipped.clip_rect, scale);
            ensure!(
                self.canvas.room > 0,
                "The overlay covers itself too many times to draw it live"
            );
        }
        self.free(&output.textures_delta.free);
        Ok(())
    }

    /// Takes over the textures of a frame that is not painted. The picture stays as it is.
    pub fn skip(&mut self, output: Frame) -> Result<()> {
        self.load(output.textures_delta.set)?;
        self.free(&output.textures_delta.free);
        Ok(())
    }

    /// The last picture as red, green, blue and alpha, row by row from the top. The colors are
    /// premultiplied: none is larger than its alpha.
    pub fn pixels(&self) -> &[[u8; 4]] {
        &self.canvas.pixels
    }

    /// How many times over the last frame covered its picture.
    #[cfg(test)]
    pub(super) fn layers(&self) -> f64 {
        let pixels = self.canvas.pixels.len();
        let covered = MAX_LAYERS * pixels.max(SMALL_PICTURE) - self.canvas.room;
        covered as f64 / pixels as f64
    }

    /// Stores new images and patches of known ones, such as new glyphs in the font atlas.
    fn load(&mut self, set: Vec<(TextureId, ImageDelta)>) -> Result<()> {
        for (id, delta) in set {
            let ImageData::Color(image) = delta.image;
            let options = delta.options;
            let Some([left, top]) = delta.pos else {
                self.textures.insert(id, Texture::new(image, options));
                continue;
            };
            let texture = self
                .textures
                .get_mut(&id)
                .with_context(|| format!("patch for texture {id:?}, which was never loaded"))?;
            let [width, height] = image.size;
            let [stride, rows] = texture.image.size;
            ensure!(
                left + width <= stride && top + height <= rows,
                "patch beyond the edges of texture {id:?}"
            );
            texture.options = options;
            // Discard all cached levels before changing their source pixels.
            texture.mipmap.take();
            let target = Arc::make_mut(&mut texture.image);
            for y in 0..height {
                let from = y * width;
                let to = (top + y) * stride + left;
                target.pixels[to..to + width].copy_from_slice(&image.pixels[from..from + width]);
            }
        }
        Ok(())
    }

    fn free(&mut self, ids: &[TextureId]) {
        for id in ids {
            self.textures.remove(id);
        }
    }
}

/// The image of a texture or one of its mipmaps.
struct Texture {
    image: Arc<ColorImage>,
    options: TextureOptions,
    /// The size of `image` as a part of the size that was loaded, across and down: 1 unless this is
    /// a mipmap.
    scale: [f32; 2],
    /// The next mipmap: `image` at half its size, made for the first triangle that reads it. All
    /// mipmaps together take a third of the memory of the loaded image, or about as much as it does
    /// if that is a single row or column.
    mipmap: OnceLock<Box<Self>>,
}

impl Texture {
    fn new(image: Arc<ColorImage>, options: TextureOptions) -> Self {
        Self {
            image,
            options,
            scale: [1.0; 2],
            mipmap: OnceLock::new(),
        }
    }

    /// The next mipmap. A single texel has none.
    fn half(&self) -> Option<&Self> {
        let size = self.image.size;
        if size == [1, 1] {
            return None;
        }
        let half = self.mipmap.get_or_init(|| {
            let image = halve(&self.image);
            let scale =
                std::array::from_fn(|i| self.scale[i] * image.size[i] as f32 / size[i] as f32);
            Box::new(Self {
                image: Arc::new(image),
                options: self.options,
                scale,
                mipmap: OnceLock::new(),
            })
        });
        Some(half)
    }

    /// What to read where neighboring pixels are `distance` texels apart: the image or a mipmap.
    /// For a distance between those of two, the smaller one comes along with its share.
    fn levels(&self, distance: f32, mode: TextureFilter) -> (&Self, Option<(&Self, f32)>) {
        // The first mipmap is for 2 texels, the next one for 4 and so on. Between them lie steps of
        // 1/256, as on GPUs. The steps swallow rounding errors, so a picture at exactly half its
        // size reads the first mipmap alone.
        let level = distance.log2();
        let steps = match mode {
            TextureFilter::Nearest => level.round() * 256.0,
            TextureFilter::Linear => (level * 256.0).round(),
        };
        // The cast saturates, so a texture that is not shrunk takes no step.
        let mut steps = steps as usize;
        let mut large = self;
        while steps >= 256
            && let Some(half) = large.half()
        {
            large = half;
            steps -= 256;
        }
        let small = if steps > 0 { large.half() } else { None };
        (large, small.map(|small| (small, steps as f32 / 256.0)))
    }

    /// The premultiplied color, 0 to 255, at a position in texels from the top left corner. Mipmaps
    /// take the same positions as the image that was loaded.
    fn sample(&self, [x, y]: [f32; 2], filter: TextureFilter) -> [f32; 4] {
        let [x, y] = [x * self.scale[0], y * self.scale[1]];
        match filter {
            TextureFilter::Nearest => self.texel(x.floor() as i64, y.floor() as i64),
            TextureFilter::Linear => {
                // Blend the four nearest texels in steps of 1/256, as GPUs do. The steps swallow
                // rounding errors, so text at one texel per pixel keeps its exact colors.
                let [x, y] = [x, y].map(|v| ((v - 0.5) * 256.0).round() as i64);
                let [left, top] = [x >> 8, y >> 8];
                let [right_share, bottom_share] = [x & 255, y & 255].map(|v| v as f32 / 256.0);
                if right_share == 0.0 && bottom_share == 0.0 {
                    // Such text takes a single texel.
                    return self.texel(left, top);
                }
                let row = |y| mix(self.texel(left, y), self.texel(left + 1, y), right_share);
                mix(row(top), row(top + 1), bottom_share)
            }
        }
    }

    fn texel(&self, x: i64, y: i64) -> [f32; 4] {
        let [width, height] = self.image.size;
        let index = self.wrap(y, height) * width + self.wrap(x, width);
        self.image.pixels[index].to_array().map(f32::from)
    }

    fn wrap(&self, index: i64, size: usize) -> usize {
        let size = size as i64;
        let wrapped = match self.options.wrap_mode {
            TextureWrapMode::ClampToEdge => index.clamp(0, size - 1),
            TextureWrapMode::Repeat => index.rem_euclid(size),
            TextureWrapMode::MirroredRepeat => {
                let index = index.rem_euclid(2 * size);
                index.min(2 * size - 1 - index)
            }
        };
        wrapped as usize
    }
}

/// A corner of a triangle.
#[derive(Clone, Copy)]
struct Corner {
    /// In subpixels.
    position: [i64; 2],
    /// Position in the texture, in texels.
    texel: [f32; 2],
    /// Premultiplied RGBA, 0 to 255.
    color: [f32; 4],
}

impl Corner {
    fn new(vertex: &Vertex, texture: &Texture, scale: f32) -> Self {
        // A position that is no number ends up at the origin.
        let snap = |points: f32| {
            let pixels = (points * scale).clamp(-GUARD_BAND, GUARD_BAND);
            (pixels * SUBPIXELS as f32).round() as i64
        };
        let [width, height] = texture.image.size;
        Self {
            position: [snap(vertex.pos.x), snap(vertex.pos.y)],
            texel: [vertex.uv.x * width as f32, vertex.uv.y * height as f32],
            color: vertex.color.to_array().map(f32::from),
        }
    }
}

/// An edge of a triangle whose corners run clockwise, in subpixels.
struct Edge {
    from: [i64; 2],
    along: [i64; 2],
}

impl Edge {
    fn new(from: &Corner, to: &Corner) -> Self {
        let ([x, y], [to_x, to_y]) = (from.position, to.position);
        Self {
            from: [x, y],
            along: [to_x - x, to_y - y],
        }
    }

    /// Twice the area of the triangle from the edge to a point: positive on the inner side, 0 on
    /// the edge.
    fn side(&self, [x, y]: [i64; 2]) -> i64 {
        self.along[0] * (y - self.from[1]) - self.along[1] * (x - self.from[0])
    }
}

/// The column of the first pixel center on or to the right of an edge.
/// Keep the fractional part as an exact remainder. A steep line on the
/// frametime graph can cross dozens of rows, with no further divisions.
struct Crossing {
    column: i64,
    remainder: i64,
    whole_step: i64,
    fraction_step: i64,
    denominator: i64,
}

impl Crossing {
    /// Both points are in subpixels, ordered from top to bottom.
    fn at([x, y]: [i64; 2], [end_x, end_y]: [i64; 2], row: i64) -> Self {
        let dx = end_x - x;
        let dy = end_y - y;
        debug_assert!(dy > 0);
        let denominator = dy * SUBPIXELS;
        // Round up the intersection at the row center after shifting the
        // origin to the first pixel center. Euclidean division also handles
        // negative positions and edges that step toward the left.
        let [half, scan_y] = center(0, row);
        let first = (x - half) * dy + (scan_y - y) * dx + denominator - 1;
        Self {
            column: first.div_euclid(denominator),
            remainder: first.rem_euclid(denominator),
            whole_step: dx.div_euclid(dy),
            fraction_step: dx.rem_euclid(dy) * SUBPIXELS,
            denominator,
        }
    }

    fn advance(&mut self) -> i64 {
        let current = self.column;
        self.remainder += self.fraction_step;
        let carry = i64::from(self.remainder >= self.denominator);
        self.remainder -= carry * self.denominator;
        self.column += self.whole_step + carry;
        current
    }
}

/// At a pixel center exactly on a boundary, include top and left but
/// exclude bottom and right. Use the same rounding for both ends of a
/// half-open span, so two adjoining triangles cannot leave a gap or overlap.
fn spans(
    mut points: [[i64; 2]; 3],
    columns: &Range<i64>,
    rows: &Range<i64>,
    mut draw: impl FnMut(i64, Range<i64>),
) {
    if rows.is_empty() || columns.is_empty() {
        return;
    }
    points.sort_unstable_by_key(|p| p[1]);
    let [top, middle, bottom] = points;
    let [first, split, end] = points
        .map(|[_, y]| ((y + SUBPIXELS / 2 - 1).div_euclid(SUBPIXELS)).clamp(rows.start, rows.end));
    if first == end {
        return;
    }
    let mut long = Crossing::at(top, bottom, first);
    for (a, b, part) in [(top, middle, first..split), (middle, bottom, split..end)] {
        if part.is_empty() {
            continue;
        }
        let mut short = Crossing::at(a, b, part.start);
        for y in part {
            let x = long.advance();
            let other = short.advance();
            let span = columns.start.max(x.min(other))..columns.end.min(x.max(other));
            if !span.is_empty() {
                draw(y, span);
            }
        }
    }
}

/// A picture with premultiplied alpha.
#[derive(Default)]
struct Canvas {
    size: [u32; 2],
    /// Row by row from the top.
    pixels: Vec<[u8; 4]>,
    /// How many pixels the frame may still cover. Nothing is drawn without any.
    room: usize,
}

impl Canvas {
    /// Starts a new picture in the memory of the last one.
    fn clear(&mut self, size: [u32; 2], background: Color32) {
        let [width, height] = size.map(|side| side as usize);
        self.size = size;
        self.pixels.clear();
        self.pixels.resize(width * height, background.to_array());
        self.room = MAX_LAYERS * (width * height).max(SMALL_PICTURE);
    }

    /// Draws the part of `mesh` inside `clip`, both in points, at `scale` pixels per point.
    fn paint(&mut self, mesh: &Mesh, texture: &Texture, clip: Rect, scale: f32) {
        if texture.image.pixels.is_empty() {
            return;
        }
        let pixels = |min: f32, max: f32, size: u32| {
            let [min, max] =
                [min, max].map(|v| ((v * scale).round() as i64).clamp(0, i64::from(size)));
            min..max
        };
        let columns = pixels(clip.min.x, clip.max.x, self.size[0]);
        let rows = pixels(clip.min.y, clip.max.y, self.size[1]);
        for triangle in mesh.triangles() {
            if self.room == 0 {
                return;
            }
            let corners = triangle.map(|i| Corner::new(&mesh.vertices[i as usize], texture, scale));
            self.fill(corners, texture, &columns, &rows);
        }
    }

    /// Draws a triangle on the pixels in `columns` and `rows`.
    fn fill(
        &mut self,
        [a, mut b, mut c]: [Corner; 3],
        texture: &Texture,
        columns: &Range<i64>,
        rows: &Range<i64>,
    ) {
        // Twice the area, in square subpixels.
        let mut area = Edge::new(&a, &b).side(c.position);
        if area == 0 {
            return;
        }
        if area < 0 {
            // epaint emits both windings.
            std::mem::swap(&mut b, &mut c);
            area = -area;
        }
        // Each opposite of its corner.
        let edges = [Edge::new(&b, &c), Edge::new(&c, &a), Edge::new(&a, &b)];

        let [[bx, by], [cx, cy]] =
            [b, c].map(|corner| [corner.texel[0] - a.texel[0], corner.texel[1] - a.texel[1]]);
        let (large, small, minified) = match texture.options.mipmap_mode {
            None => {
                // Keep the inexpensive area test for text and other unmipmapped textures.
                let texels = (bx * cy - by * cx).abs();
                (
                    texture,
                    None,
                    texels > area as f32 / (SUBPIXELS * SUBPIXELS) as f32,
                )
            }
            Some(mode) => {
                // Barycentric derivatives give the same texture footprint across the triangle.
                // Use the larger axis even when the picture grows in the other direction.
                let distance = |axis: usize| {
                    let [of_b, of_c] = [&edges[1], &edges[2]]
                        .map(|edge| (edge.along[axis] * SUBPIXELS) as f32 / area as f32);
                    (bx * of_b + cx * of_c).hypot(by * of_b + cy * of_c)
                };
                let footprint = distance(0).max(distance(1));
                let (large, small) = texture.levels(footprint, mode);
                (large, small, footprint > 1.0)
            }
        };
        let filter = if minified {
            texture.options.minification
        } else {
            texture.options.magnification
        };
        let sample = |position: [f32; 2]| {
            let color = large.sample(position, filter);
            match small {
                Some((small, share)) => mix(color, small.sample(position, filter), share),
                None => color,
            }
        };

        // Most triangles are plain fills: one color and one texel, the white one of the font atlas.
        // A glyph has many texels, but also just one color.
        let color = (a.color == b.color && a.color == c.color).then_some(a.color);
        let texel = (a.texel == b.texel && a.texel == c.texel).then(|| {
            if a.texel == [0.0; 2] && texture.options.wrap_mode == TextureWrapMode::ClampToEdge {
                // With a constant UV the footprint is zero. At the clamped
                // origin all four samples refer to the same atlas pixel.
                texture.image.pixels[0].to_array().map(f32::from)
            } else {
                sample(a.texel)
            }
        });
        let solid = match (color, texel) {
            (Some(color), Some(texel)) => Some(multiply(color, texel)),
            _ => None,
        };

        let mut covered = 0;
        spans(
            [a.position, b.position, c.position],
            columns,
            rows,
            |y, span| {
                covered += (span.end - span.start) as usize;
                let row = y as usize * self.size[0] as usize;
                let pixels = &mut self.pixels[row + span.start as usize..row + span.end as usize];
                match solid {
                    Some(color) => blend_solid(pixels, color),
                    None => {
                        for (pixel, x) in pixels.iter_mut().zip(span) {
                            let shares = [&edges[1], &edges[2]]
                                .map(|edge| edge.side(center(x, y)) as f32 / area as f32);
                            let texel = texel.unwrap_or_else(|| {
                                sample(interpolate([a.texel, b.texel, c.texel], shares))
                            });
                            if texel == [0.0; 4] {
                                // Much of the box around a glyph is empty.
                                continue;
                            }
                            let color = color.unwrap_or_else(|| {
                                interpolate([a.color, b.color, c.color], shares)
                            });
                            *pixel = blend(*pixel, multiply(color, texel));
                        }
                    }
                }
            },
        );
        self.room = self.room.saturating_sub(covered);
    }
}

/// The HUD panel usually covers a clear background. On a flat span, one
/// blend and a slice fill produce exactly the same rounded alpha and RGB
/// as blending each pixel independently. Keep the general path for detail.
fn blend_solid(pixels: &mut [[u8; 4]], color: [f32; 4]) {
    if color[3] == 255.0 {
        pixels.fill(blend([0; 4], color));
    } else if pixels.len() >= 4 && pixels[1..].iter().all(|&p| p == pixels[0]) {
        pixels.fill(blend(pixels[0], color));
    } else {
        for pixel in pixels {
            *pixel = blend(*pixel, color);
        }
    }
}

/// The center of a pixel, in subpixels.
fn center(x: i64, y: i64) -> [i64; 2] {
    [x, y].map(|pixel| pixel * SUBPIXELS + SUBPIXELS / 2)
}

/// A value inside a triangle, from its values at the corners and the shares of `b` and `c`.
fn interpolate<const N: usize>([a, b, c]: [[f32; N]; 3], [of_b, of_c]: [f32; 2]) -> [f32; N] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * of_b + (c[i] - a[i]) * of_c)
}

fn mix(a: [f32; 4], b: [f32; 4], share_of_b: f32) -> [f32; 4] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * share_of_b)
}

/// The product of two colors from 0 to 255.
fn multiply(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|i| a[i] * b[i] / 255.0)
}

/// Puts a premultiplied color over another one.
///
/// Additive colors are larger than their alpha. Over an opaque color they saturate, but a color
/// below that is translucent itself has no room for them and cuts them off at its alpha.
fn blend(below: [u8; 4], color: [f32; 4]) -> [u8; 4] {
    let transparency = 1.0 - color[3] / 255.0;
    // The cast saturates.
    let sum: [u8; 4] =
        std::array::from_fn(|i| (color[i] + f32::from(below[i]) * transparency + 0.5) as u8);
    sum.map(|channel| channel.min(sum[3]))
}

/// The next mipmap of an image: half as wide and high, rounded down, but at least one texel.
///
/// Each texel is the mean of the part of the image it covers. At odd sizes such a part ends inside
/// of texels, and these count as far as they are covered. So nothing is lost at the edges, and the
/// picture keeps its place. The colors are premultiplied: what is transparent adds nothing to them.
fn halve(image: &ColorImage) -> ColorImage {
    let [columns, rows] = image.size.map(halves);
    let mut pixels = Vec::with_capacity(columns.len() * rows.len());
    for row in &rows {
        for column in &columns {
            let mut mean = [0.0_f32; 4];
            for (y, of_row) in row.samples() {
                for (x, of_column) in column.samples() {
                    let texel = image.pixels[y * image.size[0] + x].to_array();
                    let share = of_row * of_column;
                    mean = std::array::from_fn(|i| mean[i] + share * f32::from(texel[i]));
                }
            }
            let [r, g, b, a] = mean.map(|channel| (channel + 0.5) as u8);
            pixels.push(Color32::from_rgba_premultiplied(r, g, b, a));
        }
    }
    ColorImage::new([columns.len(), rows.len()], pixels)
}

/// Halving a side covers two source texels, or up to three for odd lengths.
/// Keeping these weights inline avoids a separate allocation per row and column.
struct Coverage {
    source: Range<usize>,
    weights: [f32; 3],
}

impl Coverage {
    fn samples(&self) -> impl Iterator<Item = (usize, f32)> {
        self.source.clone().zip(self.weights)
    }
}

fn halves(size: usize) -> Vec<Coverage> {
    let half = (size / 2).max(1);
    (0..half)
        .map(|index| {
            // In units of which a texel of the mipmap takes `size` and one of the row `half`.
            let [start, end] = [index * size, (index + 1) * size];
            let source = start / half..end.div_ceil(half);
            let mut weights = [0.0; 3];
            for (slot, i) in source.clone().enumerate() {
                let covered = end.min((i + 1) * half) - start.max(i * half);
                weights[slot] = covered as f32 / size as f32;
            }
            Coverage { source, weights }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use epaint::{PaintCallback, Pos2, pos2, vec2};

    fn canvas(size: [u32; 2], background: Color32) -> Canvas {
        let mut canvas = Canvas::default();
        canvas.clear(size, background);
        canvas
    }

    fn texture(texels: &[[u8; 4]], options: TextureOptions) -> Texture {
        let texels: Vec<Color32> = texels.iter().copied().map(premultiplied).collect();
        Texture::new(
            Arc::new(ColorImage::new([texels.len(), 1], texels)),
            options,
        )
    }

    /// What the pictures of a design ask for.
    const MIPMAPPED: TextureOptions =
        TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));

    /// Eight texels in a row. The mipmaps are 40, 200, 40, 160, then 120, 100 and then 110.
    const ROW: [u8; 8] = [0, 80, 160, 240, 40, 40, 200, 120];

    fn gray(size: [usize; 2], texels: &[u8], options: TextureOptions) -> Texture {
        Texture::new(Arc::new(ColorImage::from_gray(size, texels)), options)
    }

    /// Black and white columns, each one texel wide.
    fn stripes(options: TextureOptions) -> Texture {
        let texels: Vec<u8> = (0..72 * 36).map(|i| (i % 2) as u8 * 255).collect();
        gray([72, 36], &texels, options)
    }

    /// The pixels of a picture that a whole texture fills.
    fn drawn(texture: &Texture, size: [u32; 2]) -> Vec<[u8; 4]> {
        let mut canvas = canvas(size, Color32::TRANSPARENT);
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(size[0] as f32, size[1] as f32));
        let mut mesh = Mesh::default();
        mesh.add_rect_with_uv(rect, area(0.0, 0.0, 1.0, 1.0), Color32::WHITE);
        canvas.paint(&mesh, texture, rect, 1.0);
        canvas.pixels
    }

    fn reds(pixels: &[[u8; 4]]) -> Vec<u8> {
        pixels.iter().map(|pixel| pixel[0]).collect()
    }

    fn premultiplied([r, g, b, a]: [u8; 4]) -> Color32 {
        Color32::from_rgba_premultiplied(r, g, b, a)
    }

    fn area(left: f32, top: f32, right: f32, bottom: f32) -> Rect {
        Rect::from_min_max(pos2(left, top), pos2(right, bottom))
    }

    /// Paints a mesh that has no texture, for which epaint takes a white texel.
    fn paint(canvas: &mut Canvas, mesh: &Mesh, clip: Rect) {
        let white = texture(&[[255; 4]], TextureOptions::LINEAR);
        canvas.paint(mesh, &white, clip, 1.0);
    }

    fn fill(canvas: &mut Canvas, rect: Rect, clip: Rect, color: [u8; 4]) {
        let mut mesh = Mesh::default();
        mesh.add_colored_rect(rect, premultiplied(color));
        paint(canvas, &mesh, clip);
    }

    #[test]
    fn scanline_spans_match_pixel_center_edge_tests() {
        fn check(points: [[i64; 2]; 3], columns: Range<i64>, rows: Range<i64>) {
            let mut actual = Vec::new();
            spans(points, &columns, &rows, |y, span| {
                actual.extend(span.map(|x| (y, x)));
            });

            // Reference implementation. Evaluate all three half-planes directly
            // at every pixel center, with ties resolved by the top-left rule.
            let side = |[ax, ay]: [i64; 2], [bx, by]: [i64; 2], [x, y]: [i64; 2]| {
                (bx - ax) * (y - ay) - (by - ay) * (x - ax)
            };
            let [a, mut b, mut c] = points;
            if side(a, b, c) < 0 {
                std::mem::swap(&mut b, &mut c);
            }
            let mut expected = Vec::new();
            for y in rows {
                for x in columns.clone() {
                    if [(a, b), (b, c), (c, a)].into_iter().all(|(p, q)| {
                        let distance = side(p, q, center(x, y));
                        let top_left = q[1] < p[1] || (q[1] == p[1] && q[0] > p[0]);
                        distance > 0 || (distance == 0 && top_left)
                    }) {
                        expected.push((y, x));
                    }
                }
            }
            assert_eq!(actual, expected, "{points:?}");
        }

        // Both windings, exact center hits, subpixel offsets, nearly flat
        // and nearly vertical edges, a clipped start and extreme coordinates.
        let limit = GUARD_BAND as i64 * SUBPIXELS;
        let points = [
            center(0, 0),
            center(5, 0),
            center(0, 5),
            center(5, 5),
            center(2, 2),
            [127, 129],
            [129, 127],
            [-312, 803],
            [-limit, -limit],
            [limit, limit],
        ];
        for a in points {
            for b in points {
                for c in points {
                    check([a, b, c], 0..6, 0..6);
                }
            }
        }
        let tall = [
            [-123, -8000 * SUBPIXELS],
            [3 * SUBPIXELS + 7, 18000 * SUBPIXELS],
            center(6, 0),
        ];
        check(tall, 1..7, 6123..6146);
        check(tall, 1..7, 0..4096);
    }

    #[test]
    fn solid_spans_match_individual_premultiplied_blends() {
        for color in [
            [35.25, 29.75, 45.0, 130.75],
            [255.0, 3.0, 6.0, 255.0],
            [160.0, 25.0, 3.0, 0.0],
            [0.0; 4],
        ] {
            for size in [1, 3, 4, 32, 200] {
                for edge in [None, Some(size / 2), Some(size - 1)] {
                    let mut row = vec![[35, 55, 10, 60]; size];
                    if let Some(index) = edge {
                        row[index] = [10, 210, 80, 255];
                    }
                    let expected: Vec<_> = row.iter().map(|&below| blend(below, color)).collect();
                    blend_solid(&mut row, color);
                    assert_eq!(row, expected);
                }
            }
        }
    }

    #[test]
    fn two_triangles_with_a_common_edge_paint_each_pixel_once() {
        let mut canvas = canvas([6, 5], Color32::TRANSPARENT);
        let color = [100, 50, 0, 128];
        let rect = area(1.0, 1.0, 5.0, 4.0);
        fill(&mut canvas, rect, Rect::EVERYTHING, color);
        for (index, pixel) in canvas.pixels.iter().enumerate() {
            let (x, y) = (index % 6, index / 6);
            let is_inside = (1..5).contains(&x) && (1..4).contains(&y);
            let expected = if is_inside { color } else { [0; 4] };
            assert_eq!(*pixel, expected, "{x}, {y}");
        }
    }

    #[test]
    fn colors_blend_with_what_is_below_them() {
        let all = Rect::EVERYTHING;
        let blended = |background, colors: &[[u8; 4]]| {
            let mut canvas = canvas([1, 1], background);
            for color in colors {
                fill(&mut canvas, all, all, *color);
            }
            canvas.pixels[0]
        };
        let (thick, thin) = ([100, 50, 0, 128], [0, 60, 90, 100]);
        let clear = Color32::TRANSPARENT;
        assert_eq!(blended(clear, &[thick]), thick);
        // The lower color keeps 155/255 of itself.
        assert_eq!(blended(clear, &[thick, thin]), [61, 90, 90, 178]);
        assert_eq!(blended(clear, &[thick, [1, 2, 3, 255]]), [1, 2, 3, 255]);

        // An opaque picture stays opaque, and additive colors saturate.
        let opaque = Color32::from_rgb(8, 8, 8);
        assert_eq!(blended(opaque, &[thick]), [104, 54, 4, 255]);
        let glow = [200, 1, 1, 0];
        assert_eq!(blended(opaque, &[thick, glow]), [255, 55, 5, 255]);
    }

    #[test]
    fn no_color_is_larger_than_its_alpha() {
        let mut canvas = canvas([8, 8], Color32::TRANSPARENT);
        let mut gradient = Mesh::default();
        gradient.colored_vertex(pos2(0.0, 0.0), Color32::WHITE);
        gradient.colored_vertex(pos2(8.0, 0.0), Color32::TRANSPARENT);
        gradient.colored_vertex(pos2(0.0, 8.0), premultiplied([10, 200, 3, 200]));
        gradient.add_triangle(0, 1, 2);
        paint(&mut canvas, &gradient, Rect::EVERYTHING);
        let glow = [40, 40, 40, 0];
        fill(&mut canvas, Rect::EVERYTHING, Rect::EVERYTHING, glow);

        let mut colors = canvas.pixels.iter();
        assert!(colors.all(|[r, g, b, alpha]| r.max(g).max(b) <= alpha));
        let strongest = canvas.pixels.iter().map(|color| color[3]).max();
        assert!(strongest > Some(200), "{strongest:?}");
    }

    #[test]
    fn nothing_is_painted_outside_the_clip_rectangle_and_the_picture() {
        let color = [9; 4];
        let mut canvas = canvas([4, 1], Color32::TRANSPARENT);
        // It is rounded to whole pixels.
        let clip = area(0.6, -9.0, 2.4, 9.0);
        fill(&mut canvas, Rect::EVERYTHING, clip, color);
        assert_eq!(canvas.pixels, [[0; 4], color, [0; 4], [0; 4]]);

        // Whatever the position, this neither fails nor changes the size.
        for wild in [f32::NAN, f32::INFINITY, -1e30] {
            let rect = area(wild, wild, 3.0, 1.0);
            fill(&mut canvas, rect, Rect::EVERYTHING, color);
            fill(&mut canvas, Rect::EVERYTHING, rect, color);
        }
        assert_eq!(canvas.pixels.len(), 4);
    }

    #[test]
    fn a_texture_is_exact_at_its_own_size_and_smooth_when_it_is_larger() {
        let shown = |width: u32, options| {
            let mut canvas = canvas([width, 1], Color32::TRANSPARENT);
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(width as f32, 1.0));
            let mut mesh = Mesh::default();
            mesh.add_rect_with_uv(rect, area(0.0, 0.0, 1.0, 1.0), Color32::WHITE);
            let texture = texture(&[[0, 0, 0, 255], [255; 4]], options);
            canvas.paint(&mesh, &texture, rect, 1.0);
            canvas.pixels.iter().map(|c| c[0]).collect::<Vec<_>>()
        };
        assert_eq!(shown(2, TextureOptions::LINEAR), [0, 255]);
        assert_eq!(shown(4, TextureOptions::LINEAR), [0, 64, 191, 255]);
        assert_eq!(shown(4, TextureOptions::NEAREST), [0, 0, 255, 255]);
    }

    #[test]
    fn a_mipmap_holds_the_mean_of_what_each_texel_covers() {
        let halved = |size, texels: &[u8]| {
            let half = halve(&ColorImage::from_gray(size, texels));
            let texels: Vec<u8> = half.pixels.iter().map(Color32::r).collect();
            (half.size, texels)
        };
        let blocks = [0, 40, 100, 100, 80, 120, 100, 104];
        assert_eq!(halved([4, 2], &blocks), ([2, 1], vec![60, 101]));
        // Of five texels, each half covers two and a half: 2/5, 2/5 and 1/5 of it.
        let five = [10, 20, 30, 40, 50];
        assert_eq!(halved([5, 1], &five), ([2, 1], vec![18, 42]));
        assert_eq!(halved([1, 5], &five), ([1, 2], vec![18, 42]));
        let nine = [0, 9, 18, 27, 36, 45, 54, 63, 72];
        assert_eq!(halved([3, 3], &nine), ([1, 1], vec![36]));

        // A side of one texel stays while the other one still shrinks.
        let flat = gray([13, 3], &[77; 39], MIPMAPPED);
        let mut sizes = Vec::new();
        let mut level = &flat;
        while let Some(half) = level.half() {
            let texels = &half.image.pixels;
            assert!(texels.iter().all(|c| *c == Color32::from_gray(77)));
            sizes.push(half.image.size);
            level = half;
        }
        assert_eq!(sizes, [[6, 1], [3, 1], [1, 1]]);
    }

    #[test]
    fn mipmaps_turn_fine_stripes_into_an_even_gray() {
        let texture = stripes(MIPMAPPED);
        // 4, 4.5, 6, 8 to 9 and 9 times smaller.
        for size in [[18, 9], [16, 8], [12, 6], [9, 4], [8, 4]] {
            let pixels = drawn(&texture, size);
            let is_even = pixels.iter().all(|c| *c == [128, 128, 128, 255]);
            assert!(is_even, "{size:?}");
        }
    }

    #[test]
    fn a_texture_that_asks_for_no_mipmaps_gets_none() {
        for options in [TextureOptions::LINEAR, TextureOptions::NEAREST] {
            let texture = stripes(options);
            // Of nine texels one shows, and these alternate again.
            let pixels = drawn(&texture, [8, 4]);
            assert_eq!(reds(&pixels[..8]), [0, 255, 0, 255, 0, 255, 0, 255]);
            assert!(texture.mipmap.get().is_none());
        }
    }

    #[test]
    fn each_triangle_reads_the_mipmap_for_its_size() {
        let texture = gray([8, 1], &ROW, MIPMAPPED);
        // At its own size and larger, a picture needs none.
        assert_eq!(reds(&drawn(&texture, [8, 1])), ROW);
        assert_eq!(drawn(&texture, [20, 3]).len(), 60);
        assert!(texture.mipmap.get().is_none());

        // One mesh with a picture in every row.
        let mut mesh = Mesh::default();
        for (row, width) in [8.0, 4.0, 2.0, 1.0].into_iter().enumerate() {
            let rect = Rect::from_min_size(pos2(0.0, row as f32), vec2(width, 1.0));
            mesh.add_rect_with_uv(rect, area(0.0, 0.0, 1.0, 1.0), Color32::WHITE);
        }
        let mut canvas = canvas([8, 4], Color32::TRANSPARENT);
        canvas.paint(&mesh, &texture, Rect::EVERYTHING, 1.0);
        let expected = [
            ROW,
            [40, 200, 40, 160, 0, 0, 0, 0],
            [120, 100, 0, 0, 0, 0, 0, 0],
            [110, 0, 0, 0, 0, 0, 0, 0],
        ];
        assert_eq!(reds(&canvas.pixels), expected.as_flattened());

        // Pulled down over more pixels than it has texels, it still shrinks across.
        assert_eq!(reds(&drawn(&texture, [2, 5])), [120, 100].repeat(5));

        // Turned, so that the row runs down.
        let mut turned = Mesh::default();
        let place = area(0.0, 0.0, 1.0, 2.0);
        turned.add_rect_with_uv(place, area(0.0, 0.0, 1.0, 1.0), Color32::WHITE);
        for vertex in &mut turned.vertices {
            vertex.uv = pos2(vertex.uv.y, vertex.uv.x);
        }
        canvas.clear([1, 2], Color32::TRANSPARENT);
        canvas.paint(&turned, &texture, Rect::EVERYTHING, 1.0);
        assert_eq!(reds(&canvas.pixels), [120, 100]);
    }

    #[test]
    fn between_two_mipmaps_both_show_or_only_the_nearer_one() {
        // For 8/3 texels per pixel, the second mipmap takes log2(8/3) - 1 of the color: 106/256.
        let shown = |mode| {
            let options = TextureOptions::LINEAR.with_mipmap_mode(Some(mode));
            reds(&drawn(&gray([8, 1], &ROW, options), [3, 1]))
        };
        assert_eq!(shown(TextureFilter::Nearest), [67, 120, 140]);
        assert_eq!(shown(TextureFilter::Linear), [89, 116, 123]);
    }

    #[test]
    fn a_small_picture_keeps_its_place_at_odd_sizes() {
        // A white line in the middle of 45 texels. The third mipmap has 28 in the middle of 5, the
        // fourth one 6 in both of 2, and at 9 texels per pixel it takes a sixth of the color.
        let mut line = [0; 45];
        line[22] = 255;
        for (size, small) in [([45, 1], [5, 1]), ([1, 45], [1, 5])] {
            let pixels = drawn(&gray(size, &line, MIPMAPPED), small);
            assert_eq!(reds(&pixels), [1, 1, 24, 1, 1], "{size:?}");
        }
    }

    #[test]
    fn a_small_picture_keeps_its_colors_where_it_is_transparent() {
        // Beside nothing, red gets thinner and not darker.
        let (red, clear) = ([255, 0, 0, 255], [0; 4]);
        let edges = texture(&[red, clear, red, clear], MIPMAPPED);
        for width in [2, 1] {
            let pixels = drawn(&edges, [width, 1]);
            assert!(pixels.iter().all(|c| *c == [128, 0, 0, 128]), "{width}");
        }

        // An even color stays as it is, whatever the shares of the texels.
        let glass = [10, 40, 30, 90];
        let image = ColorImage::filled([37, 23], premultiplied(glass));
        let pane = Texture::new(Arc::new(image), MIPMAPPED);
        for size in [[37, 23], [30, 19], [9, 5], [4, 3], [1, 1]] {
            let pixels = drawn(&pane, size);
            assert!(pixels.iter().all(|c| *c == glass), "{size:?}");
        }
    }

    #[test]
    fn a_patch_shows_in_the_mipmaps_too() {
        let id = TextureId::Managed(7);
        let mut renderer = Renderer::default();
        let black = ColorImage::filled([4, 4], Color32::BLACK);
        let whole = ImageDelta::full(black, MIPMAPPED);
        renderer.load(vec![(id, whole)]).unwrap();
        let before = drawn(&renderer.textures[&id], [1, 1]);
        assert_eq!(before, [[0, 0, 0, 255]]);

        let white = ColorImage::filled([2, 4], Color32::WHITE);
        let patch = ImageDelta::partial([2, 0], white, MIPMAPPED);
        renderer.load(vec![(id, patch)]).unwrap();
        let after = drawn(&renderer.textures[&id], [1, 1]);
        assert_eq!(after, [[128, 128, 128, 255]]);
    }

    #[test]
    fn a_patch_only_fits_into_a_texture_that_is_loaded() {
        let id = TextureId::Managed(7);
        let options = TextureOptions::LINEAR;
        let patch = |corner| {
            let image = ColorImage::filled([2, 1], Color32::RED);
            vec![(id, ImageDelta::partial(corner, image, options))]
        };
        let mut renderer = Renderer::default();
        assert!(renderer.load(patch([0, 0])).is_err());

        let blank = ColorImage::filled([3, 2], Color32::BLACK);
        let whole = ImageDelta::full(blank, options);
        renderer.load(vec![(id, whole)]).unwrap();
        renderer.load(patch([1, 1])).unwrap();
        for corner in [[2, 0], [0, 2]] {
            assert!(renderer.load(patch(corner)).is_err(), "{corner:?}");
        }
        let (black, red) = (Color32::BLACK, Color32::RED);
        let expected = [black, black, black, black, red, red];
        assert_eq!(renderer.textures[&id].image.pixels, expected);

        renderer.free(&[id]);
        assert!(renderer.textures.is_empty());
    }

    #[test]
    fn a_frame_that_needs_a_gpu_is_an_error() {
        let board = crate::overlay::paint::Artboard::default();
        let output = board.draw(1., Rect::EVERYTHING, |p| {
            p.add(PaintCallback {
                rect: area(0.0, 0.0, 4.0, 4.0),
                callback: Arc::new(()),
            });
        });
        let mut renderer = Renderer::default();
        let result = renderer.paint(output, [4, 4], Color32::TRANSPARENT);
        assert!(result.is_err());
    }
}
