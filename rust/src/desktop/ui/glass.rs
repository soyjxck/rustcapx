//! A static color wash behind the workspace gives the lenses something to refract.
//! Only a handful of surfaces sample the framebuffer. Scrolling lists and ordinary
//! buttons use translucent fills and the same bevel, without a backdrop pass per row.
use super::{Palette, px};
use gpui::{
    Background, BoxShadow, Div, Hsla, ImageFrame, LiquidGlass, Refraction, RenderImage, Styled,
    div, linear_color_stop, linear_gradient, rgba,
};
use std::{sync::Arc, time::Duration};

/// Built once per application and reused at any window size or zoom.
pub(in crate::desktop) fn ambient(dark: bool) -> Option<Arc<RenderImage>> {
    let frame = ImageFrame::from_rgba(wash(dark), Duration::ZERO).ok()?;
    Some(Arc::new(RenderImage::from_frames([frame])))
}

pub(super) fn wash(dark: bool) -> image::RgbaImage {
    // Normalized centre, falloff radii and colour. The bright areas are confined
    // to the header and rail, away from the plot axes and data tables.
    let (base, lights) = if dark {
        (
            0x141d2b,
            [
                (0.148, 0.42, 0.102, 0.255, 0x633951),
                (0.12, 0.08, 0.245, 0.26, 0x38354e),
                (0.36, -0.02, 0.11, 0.18, 0x484b73),
                (0.32, 0.19, 0.11, 0.08, 0x474566),
                (0.16, 0.91, 0.25, 0.37, 0x332d46),
                (0.73, 0.07, 0.23, 0.29, 0x43344a),
                (0.745, 0.16, 0.064, 0.109, 0x82505b),
                (0.903, 0.168, 0.046, 0.109, 0x855847),
                (0.59, 1.10, 0.17, 0.17, 0x34445e),
                (0.99, 0.31, 0.085, 0.37, 0x262f3d),
            ],
        )
    } else {
        (
            0xe6eefb,
            [
                (0.08, 0.89, 0.16, 0.54, 0xe6dafa),
                (0.14, 0.38, 0.095, 0.093, 0xf6dfea),
                (0.10, 0.16, 0.075, 0.138, 0xf1f5ff),
                (0.04, 0.61, 0.075, 0.20, 0xdedafb),
                (0.40, 0.11, 0.19, 0.33, 0xcfe3ff),
                (0.66, 0.12, 0.12, 0.23, 0xe6e4f8),
                (0.844, 0.136, 0.126, 0.16, 0xffdfd6),
                (0.98, 0.37, 0.10, 0.23, 0xc9d9ef),
                (0.64, 1.00, 0.17, 0.26, 0xc8e1fa),
                (0.90, 0.88, 0.21, 0.30, 0xe8f4ff),
            ],
        )
    };
    let channels = |color: u32| {
        [
            (color >> 16) as f32,
            (color >> 8 & 255) as f32,
            (color & 255) as f32,
        ]
    };
    image::RgbaImage::from_fn(192, 120, |u, v| {
        let mut rgb = channels(base);
        for (x, y, rx, ry, tint) in lights {
            let dx = (u as f32 / 191. - x) / rx;
            let dy = (v as f32 / 119. - y) / ry;
            let weight = (-(dx * dx + dy * dy)).exp();
            for (tone, target) in rgb.iter_mut().zip(channels(tint)) {
                *tone += (target - *tone) * weight;
            }
        }
        let [r, g, b] = rgb.map(|c| c.round() as u8);
        image::Rgba([r, g, b, 255])
    })
}

fn gradient([top, bottom]: [u32; 2]) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(rgba(top), 0.),
        linear_color_stop(rgba(bottom), 1.),
    )
}

// Hibiki's compact control and raised-panel optics, in logical pixels.
fn lens(raised: bool) -> LiquidGlass {
    let (bend, rim, blur, dispersion, highlight) = if raised {
        (26., 24., 12., 0.11, 0.95)
    } else {
        (15., 18., 2.5, 0.15, 0.96)
    };
    LiquidGlass {
        refraction: Refraction {
            displacement: f32::from(px(bend)),
            rim_width: f32::from(px(rim)),
            blur_radius: f32::from(px(blur)),
            dispersion,
        },
        highlight,
        ..Default::default()
    }
}

fn rim(dark: bool, raised: bool) -> Vec<BoxShadow> {
    let inset = |dy, rgb| {
        BoxShadow::new(px(0.), px(dy), rgba(rgb).into())
            .blur_radius(px(1.6))
            .inset()
    };
    vec![
        inset(1., if dark { 0xffffff37 } else { 0xffffffef }),
        inset(-1., if dark { 0xffffff10 } else { 0xffffff77 }),
        BoxShadow::new(
            px(0.),
            px(if raised { 6. } else { 3. }),
            rgba(match (dark, raised) {
                (true, true) => 0x02071518,
                (true, false) => 0x09041626,
                (false, true) => 0x333f6a13,
                (false, false) => 0x25396529,
            })
            .into(),
        )
        .blur_radius(px(if raised { 16. } else { 8. })),
    ]
}

/// Light gathers along the inner edge of the thicker, rounded lenses.
fn lit_rim(p: Palette, raised: bool) -> Vec<BoxShadow> {
    let mut shadows = rim(p.dark, raised);
    let softness = if raised { 10. } else { 6. };
    for (dy, alpha) in [(3., 0.22), (-3., 0.15)] {
        let light = gpui::white().opacity(if p.dark { alpha } else { alpha * 3. });
        shadows.push(
            BoxShadow::new(px(0.), px(dy), light)
                .blur_radius(px(softness))
                .inset(),
        );
    }
    shadows
}

pub(crate) fn panel(p: Palette) -> Div {
    super::col()
        .bg(if p.dark {
            gradient([0x3d3b4e58, 0x24293760])
        } else {
            gradient([0xffffffaa, 0xffffffcc])
        })
        .border_1()
        .border_color(rgba(if p.dark { 0xffffff24 } else { 0xffffffc8 }))
        .shadow(rim(p.dark, true))
}

pub(super) fn metric_tint(p: Palette) -> [u32; 2] {
    if p.dark {
        [0x615f742a, 0x312d412b]
    } else {
        [0xffffff58, 0xffffff23]
    }
}

pub(crate) fn metrics(p: Palette) -> Div {
    div()
        .rounded(px(17.))
        .liquid_glass(lens(true))
        .bg(gradient(metric_tint(p)))
        .border_1()
        .border_color(rgba(if p.dark { 0xffffff2d } else { 0xffffffcc }))
        .shadow(lit_rim(p, true))
}

pub(crate) fn plot(p: Palette) -> Hsla {
    gpui::rgb(if p.dark { 0x141720 } else { 0xfafcfe }).into()
}

pub(in crate::desktop) fn sidebar<T: Styled>(s: T, p: Palette) -> T {
    s.bg(if p.dark {
        gradient([0x372b3877, 0x282c4044])
    } else {
        gradient([0xfafaff89, 0xfffbff37])
    })
    .border_1()
    .border_color(rgba(if p.dark { 0xffffff19 } else { 0xffffffad }))
    .shadow(rim(p.dark, true))
}

pub(in crate::desktop) fn navigation<T: Styled>(s: T, p: Palette, active: bool) -> T {
    if active {
        s.liquid_glass(lens(false))
            .bg(if p.dark {
                gradient([0xffd6f53d, 0xffe3fc25])
            } else {
                gradient([0xffffffc0, 0xfffaff78])
            })
            .shadow(lit_rim(p, false))
            .border_color(rgba(if p.dark { 0xffffff78 } else { 0xffffffe0 }))
    } else {
        s.bg(gpui::transparent_black())
            .border_color(gpui::transparent_black())
            .shadow(Vec::new())
    }
}

pub(super) fn button_tint(p: Palette, selected: bool) -> [u32; 2] {
    match (p.dark, selected) {
        (true, true) => [0xfaf8ffff, 0xd4ccdaff],
        (true, false) => [0xffffff2d, 0xffffff0f],
        (false, true) => [0x373940ff, 0x23252fff],
        (false, false) => [0xfffffff7, 0xffffff99],
    }
}

pub(in crate::desktop) fn button_fill(p: Palette, selected: bool) -> Background {
    gradient(button_tint(p, selected))
}

pub(super) fn button_edge(p: Palette, selected: bool) -> Hsla {
    match (p.dark, selected) {
        (_, true) => p.accent,
        (true, false) => rgba(0xffffff28).into(),
        (false, false) => rgba(0xffffffcf).into(),
    }
}

pub(super) fn button<T: Styled>(s: T, p: Palette, selected: bool) -> T {
    s.bg(button_fill(p, selected))
        .border_1()
        .border_color(button_edge(p, selected))
        .shadow(rim(p.dark, false))
}

pub(in crate::desktop) fn tool<T: Styled>(s: T, p: Palette, primary: bool) -> T {
    if primary {
        if p.dark {
            s.bg(gradient([0xffc2cbff, 0xf889a1ff]))
                .border_color(rgba(0xffc3d1cc))
        } else {
            s.border_color(p.accent)
        }
    } else {
        s.liquid_glass(lens(false))
    }
}
