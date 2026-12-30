//! Still backdrops for checking HUD contrast. These are ordinary egui primitives
//! in the editor only. The floating window and exported overlays stay transparent.
use egui::{Color32, CornerRadius, Mesh, Painter, Rect, Shape, Stroke, pos2};

type Rgb = [u8; 3];

fn rgb([r, g, b]: Rgb) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Each column has a top and bottom vertex. Joining the columns avoids seams
/// along the slopes, including when the preview is drawn at fractional DPI.
fn band(painter: &Painter, rect: Rect, line: &[(f32, f32)], floor: f32, colors: [Rgb; 2]) {
    let [high, low] = colors.map(rgb);
    let mut mesh = Mesh::default();
    for (i, &(x, y)) in line.iter().enumerate() {
        let x = rect.left() + x * rect.width();
        mesh.colored_vertex(pos2(x, rect.top() + y * rect.height()), high);
        mesh.colored_vertex(pos2(x, rect.top() + floor * rect.height()), low);
        if i != 0 {
            let k = 2 * i as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k, k - 1, k + 1);
        }
    }
    painter.add(Shape::mesh(mesh));
}

pub(super) fn draw(p: &Painter, bounds: Rect, bright: bool) {
    if !p.clip_rect().intersects(bounds) || bounds.width() < 20. || bounds.height() < 20. {
        return;
    }
    let [sky, horizon, far, near, shore, lake, floor, light] = if bright {
        [
            [84, 159, 217],
            [254, 234, 191],
            [141, 169, 188],
            [83, 135, 159],
            [37, 86, 107],
            [175, 214, 222],
            [78, 151, 173],
            [255, 252, 231],
        ]
    } else {
        [
            [15, 22, 48],
            [65, 150, 163],
            [61, 87, 125],
            [34, 57, 96],
            [15, 26, 46],
            [43, 93, 117],
            [14, 30, 52],
            [187, 234, 237],
        ]
    };
    // Preserve the editor's rounded corners without a texture or stencil.
    let radius = CornerRadius::from(super::ROUNDING);
    let (top, bottom) = bounds.split_top_bottom_at_fraction(0.5);
    p.rect_filled(
        top,
        CornerRadius {
            sw: 0,
            se: 0,
            ..radius
        },
        rgb(sky),
    );
    p.rect_filled(
        bottom,
        CornerRadius {
            nw: 0,
            ne: 0,
            ..radius
        },
        rgb(floor),
    );
    let r = bounds.shrink2(egui::vec2(0., super::ROUNDING));
    let at = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    band(p, r, &[(0., 0.), (1., 0.)], 0.68, [sky, horizon]);
    let disc = at(0.74, 0.26);
    let size = (r.height() * 0.072).min(r.width() * 0.055);
    if !bright {
        for i in 1..=55 {
            let x = ((i * 83) % 193) as f32 / 193.;
            let y = ((i * i * 11 + i) % 149) as f32 / 355.;
            let a = 64 + (i * 59 % 123) as u8;
            p.circle_filled(
                at(x, y),
                if i % 9 == 0 { 1.1 } else { 0.65 },
                Color32::from_white_alpha(a),
            );
        }
    }
    for k in (1..=7).rev() {
        let tint = Color32::from_rgba_unmultiplied(
            light[0],
            light[1],
            light[2],
            if bright { 13 } else { 6 },
        );
        p.circle_filled(disc, size * (1. + k as f32 * 0.32), tint);
    }
    p.circle_filled(disc, size, rgb(light));
    // The two distant ranges and the lake give the panel both smooth gradients
    // and edges crossing behind letters at every common anchor.
    band(
        p,
        r,
        &[
            (0., 0.38),
            (0.09, 0.45),
            (0.16, 0.34),
            (0.28, 0.46),
            (0.34, 0.32),
            (0.39, 0.36),
            (0.44, 0.27),
            (0.5, 0.43),
            (0.56, 0.37),
            (0.67, 0.54),
            (0.73, 0.47),
            (0.81, 0.51),
            (0.88, 0.36),
            (0.91, 0.39),
            (1., 0.27),
        ],
        0.68,
        [far, horizon],
    );
    band(
        p,
        r,
        &[
            (0., 0.36),
            (0.14, 0.52),
            (0.23, 0.41),
            (0.29, 0.46),
            (0.38, 0.55),
            (0.46, 0.47),
            (0.58, 0.61),
            (0.67, 0.57),
            (0.76, 0.64),
            (0.91, 0.44),
            (1., 0.49),
        ],
        0.68,
        [near, far],
    );
    band(p, r, &[(0., 0.68), (1., 0.68)], 1., [lake, floor]);
    let glint = rgb(light);
    for i in 0..22 {
        let t = i as f32 / 22.;
        let x = disc.x + ((i * 11 % 19) as f32 - 9.) * t * 2.;
        let w = 3. + ((i * 13 % 17) as f32 * (0.28 + t));
        p.hline(
            (x - w)..=(x + w),
            at(0., 0.69 + 0.29 * t).y,
            Stroke::new(1_f32, glint.gamma_multiply(0.58 - 0.42 * t)),
        );
    }
    band(
        p,
        r,
        &[
            (0., 0.47),
            (0.10, 0.60),
            (0.22, 0.63),
            (0.30, 0.70),
            (0.38, 0.73),
            (0.41, 0.746),
        ],
        0.746,
        [shore, shore],
    );
    band(
        p,
        r,
        &[(0.80, 0.72), (0.86, 0.66), (0.95, 0.59), (1., 0.51)],
        0.72,
        [shore, shore],
    );
}
