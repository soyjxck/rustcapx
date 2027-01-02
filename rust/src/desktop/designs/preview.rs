// Adapted from RustBurner. Copyright (c) 2026 Afterglow contributors.
// Distributed under the MIT license in rust/notices/RustBurner-MIT.txt.
//! The editor and floating window share the same measured and rasterized HUD.
//! All hit regions are transformed along with the image after GPUI has resolved its size.
use super::{Desktop, Template};
use crate::desktop::ui::*;
use crate::overlay::{
    HudMode, Layout, Readout,
    host::{HostHud, HudFrame},
    layout::{Anchor, Metric, Preset},
};
use emath::{Rect, Vec2, vec2};
use gpui::{
    Bounds, Context, Div, ImageFrame, RenderImage, Stateful, canvas, div, linear_color_stop,
    linear_gradient, point, prelude::*, px, rgb, size,
};
use std::{sync::Arc, time::Duration};

#[derive(Default)]
pub(super) struct Pictures {
    renderer: HostHud,
    preview: Option<Cached>,
    presets: [Option<Cached>; Preset::ALL.len()],
}

struct Cached {
    layout: Layout,
    readout: Readout,
    // Each new import clears Pictures, even if its name and size are the same.
    template_scale: Option<f32>,
    picture: Picture,
}

impl Cached {
    /// Draws only if the last picture of this kind would look different.
    fn draw(
        cached: &mut Option<Self>,
        renderer: &mut HostHud,
        layout: &Layout,
        values: &Readout,
        design: Option<(&Template, f32)>,
    ) -> Picture {
        let template_scale = design.map(|(_, scale)| scale);
        let shows_clock = design.map_or_else(
            || layout.shows(Metric::Capture),
            |(template, _)| template.shows_clock(),
        );
        if let Some(last) = cached
            && last.template_scale == template_scale
            && last.layout == *layout
            && last.readout.looks_like(values, shows_clock)
        {
            return last.picture.clone();
        }
        let picture = Picture::render(renderer, layout, values, design);
        *cached = Some(Self {
            layout: layout.clone(),
            readout: values.clone(),
            template_scale,
            picture: picture.clone(),
        });
        picture
    }
}

#[derive(Clone)]
pub(super) struct Picture {
    image: Option<Arc<RenderImage>>,
    cells: Vec<(Metric, Rect)>,
    pub(super) extent: Vec2,
    message: String,
}

impl Pictures {
    pub(super) fn template(
        &mut self,
        layout: &Layout,
        values: &Readout,
        template: &Template,
        scale: f32,
        p: Palette,
    ) -> Div {
        let bounds = template.size();
        let fit = scale
            .min(1600. / bounds.x)
            .min(680. / bounds.y)
            .max(crate::templates::MIN_SCALE);
        let picture = self.picture(layout, values, Some((template, fit)));
        let height = (picture.extent.y + 32.).clamp(120., 372.);
        div()
            .p(px(16.))
            .rounded(px(10.))
            .bg(p.bg)
            .h(px(height))
            .child(picture.view(None, vec![], p.muted))
    }

    pub(super) fn picture(
        &mut self,
        layout: &Layout,
        values: &Readout,
        design: Option<(&Template, f32)>,
    ) -> Picture {
        Cached::draw(
            &mut self.preview,
            &mut self.renderer,
            layout,
            values,
            design,
        )
    }

    /// A thumbnail of each preset, in their order.
    pub(super) fn presets(&mut self, layout: &Layout, values: &Readout) -> Vec<Picture> {
        Preset::ALL
            .into_iter()
            .zip(&mut self.presets)
            .map(|(preset, cached)| {
                let mut sample = layout.clone();
                preset.apply(&mut sample);
                sample.scale = 0.75;
                Cached::draw(cached, &mut self.renderer, &sample, values, None)
            })
            .collect()
    }
}

// The host blends premultiplied RGBA. GPUI accepts straight BGRA sprites.
fn image(frame: HudFrame<'_>) -> anyhow::Result<ImageFrame> {
    let mut pixels = frame.pixels.to_vec();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        if (1..255).contains(&alpha) {
            for color in &mut pixel[..3] {
                *color = ((u16::from(*color) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
        pixel.swap(0, 2);
    }
    ImageFrame::from_bgra(frame.width, frame.height, pixels, Duration::ZERO)
}

type Target = (Rect, Stateful<Div>);

impl Picture {
    fn render(
        renderer: &mut HostHud,
        layout: &Layout,
        values: &Readout,
        design: Option<(&Template, f32)>,
    ) -> Self {
        let rendered = renderer
            .render_at(layout, values, 1., design, HudMode::Live)
            .and_then(|frame| {
                if frame.width == 0 || frame.height == 0 {
                    return Ok(None);
                }
                Ok(Some((
                    vec2(frame.width as f32, frame.height as f32),
                    image(frame)?,
                )))
            });
        match rendered {
            Ok(Some((extent, frame))) => Self {
                extent,
                image: Some(Arc::new(RenderImage::from_frames([frame]))),
                cells: renderer.cells().to_vec(),
                message: String::new(),
            },
            empty => Self {
                extent: Vec2::ZERO,
                image: None,
                cells: vec![],
                message: empty.err().map_or_else(
                    || "No metric is shown. Choose one below.".into(),
                    |e| e.to_string(),
                ),
            },
        }
    }

    pub(super) fn thumbnail(self, p: Palette) -> Div {
        self.view(None, vec![], p.muted)
    }

    pub(super) fn scene(self, layout: &Layout, app: &Desktop, cx: &mut Context<Desktop>) -> Div {
        let bright = app.designs.editor.bright;
        let (top, bottom, text) = if bright {
            (0x87bde0, 0xffedcc, 0x192028)
        } else {
            (0x101a30, 0x374354, 0xc5ccda)
        };
        let targets = self
            .cells
            .iter()
            .map(|&(metric, rect)| (rect, app.metric_target(metric, true, cx)))
            .collect();
        let pos = Some((layout.anchor, layout.offset.into()));
        div()
            .debug_selector(|| "overlay-scene".into())
            .w_full()
            .h(px(250.))
            .flex_none()
            .rounded(px(10.))
            .overflow_hidden()
            .bg(linear_gradient(
                156.,
                linear_color_stop(rgb(top), 0.),
                linear_color_stop(rgb(bottom), 1.),
            ))
            .child(self.view(pos, targets, rgb(text).into()))
    }

    fn view(self, position: Option<(Anchor, Vec2)>, targets: Vec<Target>, text: gpui::Hsla) -> Div {
        let area = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden();
        let Some(image) = self.image else {
            return area.child(label(self.message, 14., text));
        };
        let extent = self.extent;
        area.child(
            canvas(
                move |bounds, window, cx| {
                    let space = vec2(f32::from(bounds.size.width), f32::from(bounds.size.height));
                    let unit = ((space.x - 6.) / extent.x)
                        .min((space.y - 6.) / extent.y)
                        .clamp(0.001, 1.);
                    let used = extent * unit;
                    let corner = match position {
                        Some((anchor, offset)) => anchor.place(offset, used, space).to_vec2(),
                        None => (space - used) * 0.5,
                    };
                    let origin = bounds.origin + point(px(corner.x), px(corner.y));
                    let rect = Bounds::new(origin, size(px(used.x), px(used.y)));
                    let hits = if targets.is_empty() {
                        None
                    } else {
                        let mut hits = div().relative().w(bounds.size.width).h(bounds.size.height);
                        for (cell, target) in targets {
                            let at = corner + cell.min.to_vec2() * unit;
                            hits = hits.child(
                                target
                                    .absolute()
                                    .left(px(at.x))
                                    .top(px(at.y))
                                    .w(px(cell.width() * unit))
                                    .h(px(cell.height() * unit)),
                            );
                        }
                        let mut hits = hits.into_any_element();
                        hits.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
                        Some(hits)
                    };
                    (rect, hits)
                },
                move |bounds, (rect, hits), window, cx| {
                    let _ = window.paint_image(bounds, rect, Default::default(), image, 0, false);
                    if let Some(mut hits) = hits {
                        hits.paint(window, cx);
                    }
                },
            )
            .size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_keeps_alpha_and_unpremultiplies_each_color_channel() {
        let frame = HudFrame {
            width: 3,
            height: 1,
            pixels: &[0, 0, 0, 0, 128, 64, 0, 128, 10, 20, 30, 255],
        };
        let output = image(frame).unwrap();
        assert_eq!(
            output.as_bytes(),
            &[0, 0, 0, 0, 0, 128, 255, 128, 30, 20, 10, 255]
        );
    }

    #[test]
    fn previews_reuse_the_same_image_until_a_reading_or_layout_changes() {
        let mut previews = Pictures::default();
        let mut data = Readout::default();
        let mut layout = Layout::default();
        let initial = previews.picture(&layout, &data, None);
        assert!(!initial.cells.is_empty());
        assert!(initial.cells.iter().all(|(_, bounds)| {
            Rect::from_min_size(emath::Pos2::ZERO, initial.extent).contains_rect(*bounds)
        }));
        assert_eq!(initial.image, previews.picture(&layout, &data, None).image);
        data.fps = Some(60.);
        let changed = previews.picture(&layout, &data, None);
        assert_ne!(initial.image, changed.image);
        for item in &mut layout.items {
            item.show = false;
        }
        let empty = previews.picture(&layout, &data, None);
        assert!(empty.image.is_none() && empty.cells.is_empty());
    }

    #[test]
    fn a_running_clock_only_redraws_the_preset_that_shows_it() {
        let mut previews = Pictures::default();
        let layout = Layout::default();
        let mut data = Readout {
            fps: Some(60.),
            ..Default::default()
        };
        let before = previews.presets(&layout, &data);
        let preview = previews.picture(&layout, &data, None);
        data.elapsed_s = 1.;
        let after = previews.presets(&layout, &data);
        for ((preset, before), after) in Preset::ALL.into_iter().zip(before).zip(after) {
            let is_same = before.image == after.image;
            assert_eq!(is_same, preset != Preset::Benchmark, "{preset:?}");
        }
        assert_eq!(preview.image, previews.picture(&layout, &data, None).image);
    }
}
