//! One original mark for the running desktop and Windows file resources.
//! Generate RGBA directly so a source build needs no icon converter or assets.

/// Row and edges (thirds of the pitch) of the scan lines forming the R.
/// The last two strokes of its leg use the second comparison color.
const BARS: [(u8, f32, f32, bool); 8] = [
    (0, 0., 9., false),
    (1, 0., 3., false),
    (1, 7., 11., false),
    (2, 0., 9., false),
    (3, 0., 3., false),
    (3, 5., 9., true),
    (4, 0., 3., false),
    (4, 8., 12., true),
];

/// Pixel-aligned left, top, right and bottom edges for Windows and the GPUI desktop.
pub(crate) fn strokes(left: f32, center_y: f32, pitch: f32) -> [([f32; 4], bool); 8] {
    let bar = (pitch * 2. / 3.).round();
    let top = (center_y - (4. * pitch + bar) / 2.).round();
    let edge = |thirds: f32| left.round() + (thirds * pitch / 3.).round();
    BARS.map(|(row, from, to, leg)| {
        let y = top + f32::from(row) * pitch;
        ([edge(from), y, edge(to), y + bar], leg)
    })
}

fn tile(x: f32, y: f32) -> [u8; 4] {
    let dx = ((x - 32.).abs() - 19.).max(0.);
    let dy = ((y - 32.).abs() - 19.).max(0.);
    if dx * dx + dy * dy > 12.5 * 12.5 {
        return [0; 4];
    }
    [23, 25, 28, 255]
}

/// A four by four sample grid keeps the glyph legible at taskbar sizes.
pub fn rgba(width: u32) -> Vec<u8> {
    let scale = 64. / (width * 4) as f32;
    let mut pixels = Vec::with_capacity((width * width * 4) as usize);
    for y in 0..width {
        for x in 0..width {
            let mut sum = [0u32; 3];
            let mut count = 0;
            for j in 0..4 {
                for i in 0..4 {
                    let xx = ((x * 4 + i) as f32 + 0.5) * scale;
                    let yy = ((y * 4 + j) as f32 + 0.5) * scale;
                    let [r, g, b, alpha] = tile(xx, yy);
                    if alpha != 0 {
                        count += 1;
                        for (slot, value) in sum.iter_mut().zip([r, g, b]) {
                            *slot += u32::from(value);
                        }
                    }
                }
            }
            pixels.extend(sum.map(|v| (v / count.max(1)) as u8));
            pixels.push(((count * 255 + 8) / 16) as u8);
        }
    }
    let center = width as f32 / 2.;
    let pitch = (0.15 * width as f32).round();
    for ([left, top, right, bottom], leg) in strokes(center - 2. * pitch, center, pitch) {
        let color = if leg { [150, 155, 162, 255] } else { [255; 4] };
        for y in top as u32..bottom as u32 {
            for x in left as u32..right as u32 {
                let i = ((y * width + x) * 4) as usize;
                pixels[i..i + 4].copy_from_slice(&color);
            }
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_has_alpha_and_two_distinct_accents_at_small_sizes() {
        for side in [16, 24, 32, 48, 64, 128, 256] {
            let data = rgba(side);
            assert_eq!(data.len(), (side * side * 4) as usize);
            assert_eq!(&data[..4], &[0; 4]);
            let pixels = data.as_chunks::<4>().0;
            assert!(pixels.contains(&[255; 4]));
            assert!(pixels.contains(&[150, 155, 162, 255]));
        }
    }

    #[test]
    fn website_and_readme_use_the_windows_glyph() {
        for (leg, fill) in [(false, "white"), (true, "#969ba2")] {
            let path = strokes(0., 70., 30.)
                .into_iter()
                .filter(|(_, accent)| *accent == leg)
                .map(|([x, y, right, bottom], _)| {
                    format!("M{x} {y}h{}v{}H{x}z", right - x, bottom - y)
                })
                .collect::<Vec<_>>()
                .join(" ");
            let glyph = format!(r#"fill="{fill}" d="{path}""#);
            for svg in [
                include_str!("mark.svg"),
                include_str!("../../docs/media/header.svg"),
            ] {
                assert!(svg.contains(&glyph), "Missing glyph {glyph}");
            }
        }
    }

    #[test]
    fn the_website_has_a_copy_of_the_embedded_mark() {
        // A release may only be compiled from files below rust/, so the master is here.
        assert_eq!(
            include_str!("mark.svg"),
            include_str!("../../docs/site/mark.svg")
        );
    }

    #[test]
    fn windows_mark_has_a_counter_and_two_tone_leg() {
        let pixels = rgba(64);
        let point = |x: usize, y: usize| pixels.as_chunks::<4>().0[y * 64 + x];
        assert_eq!(point(15, 12), [255; 4]);
        assert_eq!(point(30, 22), [23, 25, 28, 255]);
        assert_eq!(point(15, 52), [255; 4]);
        assert_eq!(point(46, 52), [150, 155, 162, 255]);
    }
}
