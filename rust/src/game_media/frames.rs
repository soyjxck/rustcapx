//! Validated, top-down BGRA frames. Never copy the padding after a D3D row.
use anyhow::{Result, ensure};
use std::io::Write;

pub(super) const MAX_PIXELS: usize = 10_000_000;
pub(super) const VIDEO_WIDTH: usize = 1920;
pub(super) const VIDEO_HEIGHT: usize = 1080;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Size {
    pub width: usize,
    pub height: usize,
}

impl Size {
    pub fn checked(width: i32, height: i32) -> Result<Self> {
        ensure!(
            (1..=8192).contains(&width)
                && (1..=8192).contains(&height)
                && (width as usize) * (height as usize) <= MAX_PIXELS,
            "Choose a visible window with at most 10 million pixels and 8192 pixels per side."
        );
        Ok(Self {
            width: width as usize,
            height: height as usize,
        })
    }

    pub fn video(self) -> Result<Self> {
        let (mut width, mut height) = (self.width, self.height);
        if width > VIDEO_WIDTH {
            height = height * VIDEO_WIDTH / width;
            width = VIDEO_WIDTH;
        }
        if height > VIDEO_HEIGHT {
            width = self.width * VIDEO_HEIGHT / self.height;
            height = VIDEO_HEIGHT;
        }
        // Chroma is subsampled in both directions. Never read past an odd source edge.
        width &= !1;
        height &= !1;
        ensure!(
            width >= 64 && height >= 64,
            "The window is too small for a video."
        );
        Ok(Self { width, height })
    }

    pub fn pixels(self) -> usize {
        self.width * self.height
    }
}

pub(super) struct Frame {
    pub size: Size,
    bgra: Vec<u8>,
}

impl Frame {
    /// Downsample on readback so the encoder queue never holds full 4K frames.
    pub fn from_rows<'a>(
        source: Size,
        output: Size,
        row: impl Fn(usize) -> &'a [u8],
    ) -> Result<Self> {
        ensure!(
            output.width > 0
                && output.height > 0
                && output.width <= source.width
                && output.height <= source.height,
            "Invalid capture dimensions."
        );
        let mut bgra = Vec::with_capacity(output.pixels() * 4);
        if source == output {
            for y in 0..source.height {
                let src = row(y);
                ensure!(src.len() >= source.width * 4, "Incomplete capture row.");
                bgra.extend_from_slice(&src[..source.width * 4]);
            }
        } else if source.width == 2 * output.width && source.height == 2 * output.height {
            // A 4K game at 1080p is an exact two-to-one reduction. Average each
            // block once instead of calculating four interpolation weights.
            for y in 0..output.height {
                let (top, bottom) = (row(2 * y), row(2 * y + 1));
                let width = source.width * 4;
                ensure!(
                    top.len() >= width && bottom.len() >= width,
                    "Incomplete capture row."
                );
                for (a, b) in top[..width]
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .zip(bottom[..width].as_chunks::<8>().0)
                {
                    let avg = |i: usize| {
                        ((u16::from(a[i])
                            + u16::from(a[4 + i])
                            + u16::from(b[i])
                            + u16::from(b[4 + i])
                            + 2)
                            / 4) as u8
                    };
                    bgra.extend_from_slice(&[avg(0), avg(1), avg(2), 255]);
                }
            }
        } else {
            // Sample pixel centres and interpolate between adjacent texels.
            let columns: Vec<_> = (0..output.width)
                .map(|x| weights(x, source.width, output.width))
                .collect();
            for y in 0..output.height {
                let (a, b, v) = weights(y, source.height, output.height);
                let (top, bottom) = (row(a), row(b));
                ensure!(
                    top.len() >= source.width * 4 && bottom.len() >= source.width * 4,
                    "Incomplete capture row."
                );
                for &(left, right, u) in &columns {
                    for c in 0..3 {
                        let (l, r) = (left * 4 + c, right * 4 + c);
                        let t = u32::from(top[l]) * (256 - u) + u32::from(top[r]) * u;
                        let b = u32::from(bottom[l]) * (256 - u) + u32::from(bottom[r]) * u;
                        bgra.push(((t * (256 - v) + b * v + 32768) >> 16) as u8);
                    }
                    bgra.push(255);
                }
            }
        }
        Ok(Self { size: output, bgra })
    }

    pub fn png(&self, out: impl Write, cancelled: impl Fn() -> bool) -> Result<()> {
        let Size { width, height } = self.size;
        let mut encoder = png::Encoder::new(out, width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        let mut stream = writer.stream_writer()?;
        let mut line = Vec::with_capacity(width * 3);
        for src in self.bgra.chunks_exact(width * 4) {
            ensure!(!cancelled(), "Screenshot discarded.");
            line.clear();
            for p in src.as_chunks::<4>().0 {
                line.extend_from_slice(&[p[2], p[1], p[0]]);
            }
            stream.write_all(&line)?;
        }
        stream.finish()?;
        writer.finish()?;
        Ok(())
    }

    /// BT.601 studio range. One luma per pixel followed by interleaved Cb/Cr,
    /// averaged over the four pixels in each 2 by 2 block.
    pub fn nv12(&self, dst: &mut [u8]) -> Result<()> {
        let Size { width, height } = self.size;
        ensure!(
            width % 2 == 0 && height % 2 == 0 && dst.len() == self.size.pixels() * 3 / 2,
            "Invalid encoder frame layout."
        );
        let (luma, chroma) = dst.split_at_mut(width * height);
        for (y, pair) in self.bgra.chunks_exact(width * 8).enumerate() {
            let (top, bottom) = pair.split_at(width * 4);
            let (yt, yb) = luma[y * 2 * width..][..2 * width].split_at_mut(width);
            let uv = &mut chroma[y * width..][..width];
            for x in (0..width).step_by(2) {
                let mut sum = [0_i32; 3];
                for (row, out) in [(top, &mut *yt), (bottom, &mut *yb)] {
                    for i in x..x + 2 {
                        let p = &row[4 * i..];
                        let (b, g, r) = (i32::from(p[0]), i32::from(p[1]), i32::from(p[2]));
                        out[i] = (16 + ((66 * r + 129 * g + 25 * b + 128) >> 8)) as u8;
                        sum[0] += r;
                        sum[1] += g;
                        sum[2] += b;
                    }
                }
                let [r, g, b] = sum;
                uv[x] = (128 + ((-38 * r - 74 * g + 112 * b + 512) >> 10)) as u8;
                uv[x + 1] = (128 + ((112 * r - 94 * g - 18 * b + 512) >> 10)) as u8;
            }
        }
        Ok(())
    }
}

fn weights(i: usize, source: usize, output: usize) -> (usize, usize, u32) {
    let centre =
        (((2 * i + 1) as u64 * source as u64 * 128 / output as u64).saturating_sub(128)) as usize;
    let first = centre / 256;
    (first, (first + 1).min(source - 1), (centre % 256) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn png_is_upright_rgb_without_padding_or_alpha() {
        let size = Size::checked(2, 2).unwrap();
        let rows = [
            [0, 0, 255, 0, 0, 255, 0, 80, 55, 66],
            [255, 0, 0, 255, 0, 0, 0, 90, 77, 88],
        ];
        let image = Frame::from_rows(size, size, |y| &rows[y]).unwrap();
        let mut file = Vec::new();
        image.png(&mut file, || false).unwrap();
        let mut decoder = png::Decoder::new(Cursor::new(file)).read_info().unwrap();
        let mut bytes = [0; 12];
        let info = decoder.next_frame(&mut bytes).unwrap();
        assert_eq!(
            (info.width, info.height, info.color_type),
            (2, 2, png::ColorType::Rgb)
        );
        assert_eq!(bytes, [255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0]);
        assert!(image.png(Vec::new(), || true).is_err());
        assert!(Frame::from_rows(size, size, |_| &[0; 7]).is_err());
    }

    #[test]
    fn dimensions_and_aspect_ratio_are_bounded_before_allocating() {
        for (w, h) in [(0, 10), (-1, 1), (1, 8193), (8192, 8192), (i32::MAX, 50)] {
            assert!(Size::checked(w, h).is_err());
        }
        for (w, h, expected) in [
            (3840, 2160, (1920, 1080)),
            (3440, 1440, (1920, 802)),
            (1080, 1920, (606, 1080)),
            (801, 601, (800, 600)),
            (320, 240, (320, 240)),
        ] {
            let size = Size::checked(w, h).unwrap().video().unwrap();
            assert_eq!((size.width, size.height), expected);
        }
        assert!(Size::checked(10, 500).unwrap().video().is_err());
    }

    #[test]
    fn odd_sizes_interpolate_without_reading_the_padding() {
        let input = Size::checked(5, 3).unwrap();
        let output = Size::checked(4, 2).unwrap();
        let rows = [
            [0u8, 0, 0, 88].repeat(5),
            [80, 160, 240, 99].repeat(5),
            [0, 0, 0, 22].repeat(5),
        ];
        let frame = Frame::from_rows(input, output, |y| &rows[y]).unwrap();
        assert_eq!(frame.bgra, [20, 40, 60, 255].repeat(8));
        assert!(Frame::from_rows(input, output, |_| &[0; 19]).is_err());
        let half = Size::checked(2, 2).unwrap();
        assert!(Frame::from_rows(Size::checked(4, 4).unwrap(), half, |_| &[0; 15]).is_err());
    }

    #[test]
    fn scaling_and_nv12_have_the_correct_colour_order() {
        let input = Size::checked(4, 4).unwrap();
        let output = Size::checked(2, 2).unwrap();
        let row = [0, 0, 255, 255].repeat(4);
        let frame = Frame::from_rows(input, output, |_| &row).unwrap();
        let mut dst = [0; 6];
        frame.nv12(&mut dst).unwrap();
        assert_eq!(dst, [82, 82, 82, 82, 90, 240]);
        let mixed = [0, 0, 0, 255, 255, 255, 255, 255].repeat(2);
        let frame = Frame::from_rows(input, output, |_| &mixed).unwrap();
        assert_eq!(frame.bgra, [128, 128, 128, 255].repeat(4));
        assert!(frame.nv12(&mut dst[..5]).is_err());
    }
}
