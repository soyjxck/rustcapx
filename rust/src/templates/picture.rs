//! Embedded pictures: from the PNG file in a design to a texture in every context that draws it.
//!
//! A picture is a PNG file that the design itself holds. No link or path is followed, and no other
//! format is decoded. A picture that is broken or too large is left out alone.

use std::collections::HashMap;
use std::fmt;
use std::io::Cursor;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use egui::epaint::TextureManager;
use egui::mutex::{Mutex, RwLock};
use egui::{
    Color32, ColorImage, Context, Rect, TextureFilter, TextureHandle, TextureId, TextureOptions,
    pos2, vec2,
};
use png::{ColorType, Transformations};
use serde::de::{Error, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

use super::design::Fit;

/// What the designer of CapFrameX writes in front of a PNG file.
const PREFIX: &str = "data:image/png;base64,";

/// The limits of that designer for a picture: the size of its file and the length of each side.
const MAX_FILE: usize = 512 * 1024;
const MAX_SIDE: u32 = 2048;
/// The pixels of all pictures in a design, 32 MiB. That is enough for two of the largest or for
/// eight that the designer made from SVG files. The public designs need a tenth of it at most.
const MAX_PIXELS: usize = 2 * 2048 * 2048;
/// What the decoder may take besides the pixels. The metadata of any file fits in.
const MAX_SCRATCH: usize = 2 * MAX_FILE;

/// How many contexts keep a picture loaded. The app has one for all of its windows.
const MAX_CONTEXTS: usize = 4;

/// Designs draw most pictures at a fraction of their size. Mipmaps keep them smooth there.
const SAMPLING: TextureOptions =
    TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));

/// All of a picture, in the coordinates of its texture.
const WHOLE: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

/// The PNG file of a picture, not decoded yet. Empty if the design has anything else in its place.
#[derive(Default)]
pub(super) struct Embedded(Vec<u8>);

impl Embedded {
    fn new(uri: &str) -> Self {
        let file = uri
            .strip_prefix(PREFIX)
            // Four characters stand for three bytes.
            .filter(|data| data.len() <= 4 * MAX_FILE.div_ceil(3))
            .and_then(|data| STANDARD.decode(data).ok());
        Self(file.unwrap_or_default())
    }
}

impl<'de> Deserialize<'de> for Embedded {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(AnyValue)
    }
}

/// Takes any JSON value. One that is no text is no picture, and no reason to refuse the design.
struct AnyValue;

impl<'de> Visitor<'de> for AnyValue {
    type Value = Embedded;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a picture")
    }

    fn visit_str<E: Error>(self, uri: &str) -> Result<Embedded, E> {
        Ok(Embedded::new(uri))
    }

    fn visit_unit<E: Error>(self) -> Result<Embedded, E> {
        Ok(Embedded::default())
    }

    fn visit_bool<E: Error>(self, _: bool) -> Result<Embedded, E> {
        self.visit_unit()
    }

    fn visit_i64<E: Error>(self, _: i64) -> Result<Embedded, E> {
        self.visit_unit()
    }

    fn visit_u64<E: Error>(self, _: u64) -> Result<Embedded, E> {
        self.visit_unit()
    }

    fn visit_f64<E: Error>(self, _: f64) -> Result<Embedded, E> {
        self.visit_unit()
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Embedded, A::Error> {
        while items.next_element::<IgnoredAny>()?.is_some() {}
        self.visit_unit()
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Embedded, A::Error> {
        while entries.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        self.visit_unit()
    }
}

/// The pictures of a design while it is compiled. Each file is decoded once, however many elements
/// show it.
pub(super) struct Pictures<'a> {
    known: HashMap<&'a [u8], Option<Arc<Picture>>>,
    /// The pixels that may still be decoded.
    room: usize,
}

impl Default for Pictures<'_> {
    fn default() -> Self {
        Self {
            known: HashMap::new(),
            room: MAX_PIXELS,
        }
    }
}

impl<'a> Pictures<'a> {
    /// None for a file that is no picture, is broken or has too many pixels.
    pub fn get(&mut self, embedded: &'a Embedded) -> Option<Arc<Picture>> {
        let file = embedded.0.as_slice();
        let room = &mut self.room;
        let picture = self
            .known
            .entry(file)
            .or_insert_with(|| decode(file, room).map(|image| Arc::new(Picture::new(image))));
        picture.clone()
    }
}

/// Decodes a PNG file if its pixels fit into what is left of the `room`.
fn decode(file: &[u8], room: &mut usize) -> Option<ColorImage> {
    let limits = png::Limits { bytes: MAX_SCRATCH };
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(file), limits);
    // Compressed metadata can unpack to any size, and nothing here needs it.
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    // Whatever the file holds comes out as gray or RGB with alpha, eight bits each.
    decoder.set_transformations(Transformations::ALPHA | Transformations::STRIP_16);

    // Only the size is read up to here. Memory for the pixels is taken once it has passed.
    let header = decoder.read_header_info().ok()?;
    if header.width.max(header.height) > MAX_SIDE {
        return None;
    }
    let size = [header.width as usize, header.height as usize];
    // A broken file does not give its room back. Otherwise many of them could take any time.
    *room = room.checked_sub(size[0] * size[1])?;

    let mut reader = decoder.read_info().ok()?;
    // The decoder unpacks the pixels and stops, however much the file holds behind them.
    let mut samples = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut samples).ok()?;
    let pixels = match frame.color_type {
        ColorType::Rgba => {
            let (texels, _) = samples.as_chunks::<4>();
            let color = |&[r, g, b, a]: &[u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
            texels.iter().map(color).collect()
        }
        ColorType::GrayscaleAlpha => {
            let (texels, _) = samples.as_chunks::<2>();
            let color = |&[v, a]: &[u8; 2]| Color32::from_rgba_unmultiplied(v, v, v, a);
            texels.iter().map(color).collect()
        }
        _ => return None,
    };
    Some(ColorImage::new(size, pixels))
}

/// A decoded picture. The elements and the copies of a template that show it share it, and with it
/// its textures. These are freed when the last one is gone.
pub(super) struct Picture {
    image: Arc<ColorImage>,
    /// The newest one last.
    textures: Mutex<Vec<Texture>>,
}

/// A picture as a context has loaded it.
struct Texture {
    /// Belongs to the context and tells it apart: the ids of textures start over in each one. The
    /// handle keeps it, so no other context can get the same address meanwhile.
    manager: Arc<RwLock<TextureManager>>,
    handle: TextureHandle,
}

impl Picture {
    fn new(image: ColorImage) -> Self {
        Self {
            image: Arc::new(image),
            textures: Mutex::default(),
        }
    }

    /// The texture for a context, which loads it when it asks for the first time. None if textures
    /// of this size are too large for it.
    pub fn texture(&self, ctx: &Context) -> Option<TextureId> {
        let manager = ctx.tex_manager();
        let mut textures = self.textures.lock();
        for texture in textures.iter() {
            if Arc::ptr_eq(&texture.manager, &manager) {
                return Some(texture.handle.id());
            }
        }

        let limit = ctx.input(|input| input.max_texture_side);
        if self.image.size.iter().any(|&side| side > limit) {
            return None;
        }
        if textures.len() == MAX_CONTEXTS {
            textures.remove(0);
        }
        let handle = ctx.load_texture("overlay picture", Arc::clone(&self.image), SAMPLING);
        let id = handle.id();
        textures.push(Texture { manager, handle });
        Some(id)
    }

    /// Where the picture goes in a place, and what part of it shows there.
    pub fn fit(&self, fit: Fit, place: Rect) -> (Rect, Rect) {
        let [width, height] = self.image.size.map(|side| side as f32);
        let size = vec2(width, height);
        // How far it has to grow in each direction to fill the place.
        let growth = place.size() / size;
        match fit {
            Fit::Contain => {
                let size = growth.min_elem() * size;
                (Rect::from_center_size(place.center(), size), WHOLE)
            }
            Fit::Cover => {
                let part = growth / growth.max_elem();
                (place, Rect::from_center_size(WHOLE.center(), part))
            }
            Fit::Stretch => (place, WHOLE),
        }
    }
}

impl fmt::Debug for Picture {
    /// Tells the size alone. What a picture shows belongs in no log.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [width, height] = self.image.size;
        write!(formatter, "Picture({width}x{height})")
    }
}

#[cfg(test)]
pub(super) mod tests {
    use egui::{RawInput, TexturesDelta};

    use super::*;

    /// The kind of a chunk and what it holds.
    type Chunk = (&'static [u8; 4], Vec<u8>);

    /// A PNG file as a design holds it.
    pub fn embed(file: &[u8]) -> String {
        format!("{PREFIX}{}", STANDARD.encode(file))
    }

    /// A PNG file, sound or not, of any chunks. The header is width, height, bit depth, color type
    /// and whether the file is interlaced.
    pub fn file(header: [u32; 5], chunks: &[Chunk]) -> Vec<u8> {
        let [width, height, depth, color, interlaced] = header;
        let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
        header.extend([depth as u8, color as u8, 0, 0, interlaced as u8]);

        let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut add = |kind: &[u8; 4], data: &[u8]| {
            let chunk = [kind.as_slice(), data].concat();
            file.extend((data.len() as u32).to_be_bytes());
            file.extend(&chunk);
            file.extend(checksum(&chunk).to_be_bytes());
        };
        add(b"IHDR", &header);
        for (kind, data) in chunks {
            add(kind, data);
        }
        add(b"IEND", &[]);
        file
    }

    /// The CRC-32 of a chunk.
    fn checksum(chunk: &[u8]) -> u32 {
        let mut sum = u32::MAX;
        for &byte in chunk {
            sum ^= u32::from(byte);
            for _ in 0..8 {
                sum = (sum >> 1) ^ (0xEDB8_8320 * (sum & 1));
            }
        }
        !sum
    }

    /// Bytes as a zlib stream that leaves them as they are.
    pub fn stored(bytes: &[u8]) -> Vec<u8> {
        let length = u16::try_from(bytes.len()).unwrap();
        let (mut first, mut second) = (1_u32, 0_u32);
        for &byte in bytes {
            first = (first + u32::from(byte)) % 65521;
            second = (second + first) % 65521;
        }
        let mut stream = vec![0x78_u8, 0x01, 0x01];
        stream.extend(length.to_le_bytes());
        stream.extend((!length).to_le_bytes());
        stream.extend(bytes);
        stream.extend(((second << 16) | first).to_be_bytes());
        stream
    }

    /// A zlib stream of a million zeros, about a thousandth of that long.
    fn zeros() -> Vec<u8> {
        let mut file = Vec::new();
        let encoder = png::Encoder::new(&mut file, 1024, 1024);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![0; 1024 * 1024]).unwrap();
        writer.finish().unwrap();
        // Behind the 33 bytes of signature and header come the length and the name of the chunk.
        let length = u32::from_be_bytes(file[33..37].try_into().unwrap());
        file[41..][..length as usize].to_vec()
    }

    fn decoded(file: &[u8]) -> Option<Vec<Color32>> {
        let mut room = MAX_PIXELS;
        decode(file, &mut room).map(|image| image.pixels)
    }

    /// Decodes a picture of one row. Its samples are packed as its bit depth and color type want.
    fn row([width, depth, color]: [u32; 3], chunks: &[Chunk], samples: &[u8]) -> Vec<Color32> {
        // In front of a row stands how it is filtered. This one is not.
        let mut bytes = vec![0_u8];
        bytes.extend(samples);
        let mut chunks = chunks.to_vec();
        chunks.push((b"IDAT", stored(&bytes)));
        decoded(&file([width, 1, depth, color, 0], &chunks)).unwrap()
    }

    fn picture(width: usize) -> Picture {
        Picture::new(ColorImage::filled([width, 1], Color32::WHITE))
    }

    /// The texture a context has for a picture in one pass, and what the pass loads and frees
    /// besides its fonts.
    fn pass(ctx: &Context, picture: Option<&Picture>) -> (Option<TextureId>, TexturesDelta) {
        let mut texture = None;
        let output = ctx.run(RawInput::default(), |ctx| {
            texture = picture.and_then(|picture| picture.texture(ctx));
        });
        let mut delta = output.textures_delta;
        delta.set.retain(|(id, _)| *id != TextureId::default());
        (texture, delta)
    }

    #[test]
    fn every_kind_of_png_gives_its_colors() {
        let rgb = Color32::from_rgb;
        let rgba = Color32::from_rgba_unmultiplied;
        let gray = Color32::from_gray;

        assert_eq!(
            row([2, 8, 6], &[], &[200, 100, 50, 128, 1, 2, 3, 0]),
            [rgba(200, 100, 50, 128), Color32::TRANSPARENT]
        );
        assert_eq!(
            row([2, 8, 2], &[], &[255, 0, 0, 1, 2, 3]),
            [rgb(255, 0, 0), rgb(1, 2, 3)]
        );
        assert_eq!(row([1, 8, 4], &[], &[90, 60]), [rgba(90, 90, 90, 60)]);
        assert_eq!(row([2, 8, 0], &[], &[0, 77]), [gray(0), gray(77)]);
        // Of 16 bits the upper eight count.
        assert_eq!(
            row([1, 16, 6], &[], &[200, 9, 100, 9, 50, 9, 128, 9]),
            [rgba(200, 100, 50, 128)]
        );
        assert_eq!(
            row([3, 1, 0], &[], &[0b1010_0000]),
            [gray(255), gray(0), gray(255)]
        );

        // A palette with less transparency than colors, and a color that is transparent.
        let palette = (b"PLTE", vec![255, 0, 0, 0, 255, 0, 0, 0, 255]);
        let transparency = (b"tRNS", vec![255, 128]);
        assert_eq!(
            row([3, 2, 3], &[palette, transparency], &[0b0001_1000]),
            [rgb(255, 0, 0), rgba(0, 255, 0, 128), rgb(0, 0, 255)]
        );
        let transparent = (b"tRNS", vec![0, 1, 0, 2, 0, 3]);
        assert_eq!(
            row([2, 8, 2], &[transparent], &[1, 2, 3, 4, 5, 6]),
            [Color32::TRANSPARENT, rgb(4, 5, 6)]
        );
    }

    #[test]
    fn an_interlaced_png_has_its_pixels_in_place() {
        const SIDE: u32 = 9;
        // Where each pass starts, and its steps to the right and down.
        let passes = [
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ];
        let mut rows: Vec<u8> = Vec::new();
        for (left, top, right, down) in passes {
            for y in (top..SIDE).step_by(down) {
                rows.push(0);
                rows.extend((left..SIDE).step_by(right).map(|x| (SIDE * y + x) as u8));
            }
        }
        let file = file([SIDE, SIDE, 8, 0, 1], &[(b"IDAT", stored(&rows))]);
        let expected: Vec<Color32> = (0..81).map(Color32::from_gray).collect();
        assert_eq!(decoded(&file), Some(expected));
    }

    #[test]
    fn an_animation_shows_its_default_image() {
        let gray = |value| stored(&[0, value]);
        // Another frame of the same size, all other fields zero.
        let mut control = vec![0_u8; 26];
        (control[7], control[11]) = (1, 1);
        // The next number in the sequence, and its pixel.
        let mut frame = vec![0_u8, 0, 0, 1];
        frame.extend(gray(200));
        let animation = file(
            [1, 1, 8, 0, 0],
            &[
                (b"acTL", vec![0, 0, 0, 1, 0, 0, 0, 0]),
                (b"IDAT", gray(100)),
                (b"fcTL", control),
                (b"fdAT", frame),
            ],
        );
        assert_eq!(decoded(&animation), Some(vec![Color32::from_gray(100)]));
    }

    #[test]
    fn only_a_png_inside_the_design_is_a_picture() {
        let file = file([1, 1, 8, 0, 0], &[(b"IDAT", stored(&[0, 1]))]);
        assert_eq!(Embedded::new(&embed(&file)).0, file);

        let data = STANDARD.encode(&file);
        for uri in [
            String::new(),
            PREFIX.to_owned(),
            data.clone(),
            format!("data:image/png,{data}"),
            format!("data:image/jpeg;base64,{data}"),
            format!("data:image/svg+xml;base64,{data}"),
            // Base64 in another alphabet, with a gap, and one character short.
            format!("{PREFIX}-_-_"),
            format!("{PREFIX} {data}"),
            format!("{PREFIX}{}", &data[1..]),
            "https://example.invalid/picture.png".to_owned(),
            "file:///C:/picture.png".to_owned(),
            r"C:\picture.png".to_owned(),
            r"\\example.invalid\share\picture.png".to_owned(),
        ] {
            assert!(Embedded::new(&uri).0.is_empty(), "{uri}");
        }

        // The largest file and one that is larger.
        let largest = "AAAA".repeat(MAX_FILE.div_ceil(3));
        assert!(!Embedded::new(&format!("{PREFIX}{largest}")).0.is_empty());
        let larger = format!("{PREFIX}{largest}AAAA");
        assert!(Embedded::new(&larger).0.is_empty());
    }

    #[test]
    fn a_broken_png_is_no_picture() {
        let rows = stored(&[0, 1, 2, 0, 3, 4]);
        let sound = file([2, 2, 8, 0, 0], &[(b"IDAT", rows.clone())]);
        assert!(decoded(&sound).is_some());
        // Wherever it ends too early, up to the checksum of its end mark.
        for length in 0..sound.len() - 4 {
            assert!(decoded(&sound[..length]).is_none(), "{length} bytes");
        }
        // Whatever byte is wrong in front of the end mark.
        for index in 0..sound.len() - 12 {
            let mut damaged = sound.clone();
            damaged[index] ^= 0x10;
            assert!(decoded(&damaged).is_none(), "byte {index}");
        }

        for (header, chunks) in [
            // No image, too little of it, one that is not compressed, and colors without a palette.
            ([2, 2, 8, 0, 0], vec![]),
            ([2, 3, 8, 0, 0], vec![(b"IDAT", rows.clone())]),
            ([2, 2, 8, 0, 0], vec![(b"IDAT", vec![0, 1, 2, 0, 3, 4])]),
            ([2, 2, 8, 3, 0], vec![(b"IDAT", rows.clone())]),
            // A bit depth, a color type and a chunk that do not exist.
            ([2, 2, 7, 0, 0], vec![(b"IDAT", rows.clone())]),
            ([2, 2, 8, 5, 0], vec![(b"IDAT", rows.clone())]),
            ([2, 2, 8, 0, 0], vec![(b"NONE", vec![]), (b"IDAT", rows)]),
        ] {
            assert!(decoded(&file(header, &chunks)).is_none(), "{header:?}");
        }
    }

    #[test]
    fn a_picture_needs_room_before_it_is_decoded() {
        // Whatever size it claims, it holds one pixel.
        let one = |width, height| file([width, height, 8, 0, 0], &[(b"IDAT", stored(&[0, 1]))]);
        let mut room = 10;
        assert!(decode(&one(1, 1), &mut room).is_some());
        assert_eq!(room, 9);
        for (width, height) in [
            (10, 1),
            (MAX_SIDE + 1, 1),
            (1, MAX_SIDE + 1),
            (u32::MAX, u32::MAX),
            (0, 1),
            (1, 0),
        ] {
            assert!(decode(&one(width, height), &mut room).is_none());
            assert_eq!(room, 9, "{width} x {height}");
        }

        // One that turns out to be broken has used its room up.
        assert!(decode(&one(3, 3), &mut room).is_none());
        assert_eq!(room, 0);
        assert!(decode(&one(1, 1), &mut room).is_none());

        // The longest sides are fine as long as there is room.
        let samples = vec![0; 1 + MAX_SIDE as usize];
        let longest = file([MAX_SIDE, 1, 8, 0, 0], &[(b"IDAT", stored(&samples))]);
        assert_eq!(decoded(&longest).map(|pixels| pixels.len()), Some(2048));
    }

    #[test]
    fn a_picture_unpacks_to_what_it_shows() {
        let zeros = zeros();
        assert!(zeros.len() < 10_000, "{} bytes", zeros.len());
        let black = Some(vec![Color32::BLACK]);
        // A million bytes behind the only pixel.
        let long = file([1, 1, 8, 0, 0], &[(b"IDAT", zeros.clone())]);
        assert_eq!(decoded(&long), black);

        // The same as metadata, and some that is large as it is.
        let text = |start: &[u8]| [start, zeros.as_slice()].concat();
        let chunks = [
            (b"iCCP", text(b"name\0\0")),
            (b"zTXt", text(b"name\0\0")),
            (b"iTXt", text(b"name\0\x01\0\0\0")),
            (b"eXIf", vec![0; 500_000]),
            (b"IDAT", stored(&[0, 0])),
        ];
        assert_eq!(decoded(&file([1, 1, 8, 0, 0], &chunks)), black);
    }

    #[test]
    fn a_file_is_decoded_once() {
        let embedded = |gray| {
            let rows = stored(&[0, gray]);
            Embedded(file([1, 1, 8, 0, 0], &[(b"IDAT", rows)]))
        };
        let [first, again, other] = [1, 1, 2].map(embedded);
        let broken = [(); 2].map(|()| Embedded(file([1, 1, 8, 0, 0], &[])));

        let mut pictures = Pictures::default();
        let picture = pictures.get(&first).unwrap();
        assert!(Arc::ptr_eq(&picture, &pictures.get(&again).unwrap()));
        assert_eq!(pictures.room, MAX_PIXELS - 1);
        assert!(!Arc::ptr_eq(&picture, &pictures.get(&other).unwrap()));
        assert_eq!(pictures.room, MAX_PIXELS - 2);
        assert!(broken.iter().all(|file| pictures.get(file).is_none()));
        assert_eq!(pictures.room, MAX_PIXELS - 3);
    }

    #[test]
    fn a_picture_fits_into_a_place_in_three_ways() {
        let picture = Picture::new(ColorImage::filled([40, 20], Color32::WHITE));
        let place = Rect::from_min_size(pos2(10.0, 20.0), vec2(20.0, 40.0));
        let inside = Rect::from_min_size(pos2(10.0, 35.0), vec2(20.0, 10.0));
        assert_eq!(picture.fit(Fit::Contain, place), (inside, WHOLE));
        // It is four times as wide as the place, relative to the height.
        let middle = Rect::from_min_max(pos2(0.375, 0.0), pos2(0.625, 1.0));
        assert_eq!(picture.fit(Fit::Cover, place), (place, middle));
        assert_eq!(picture.fit(Fit::Stretch, place), (place, WHOLE));
    }

    #[test]
    fn each_context_loads_a_picture_once_and_frees_it() {
        let picture = picture(3);
        let contexts = [(); 2].map(|()| Context::default());
        let textures = contexts.each_ref().map(|ctx| {
            let (texture, delta) = pass(ctx, Some(&picture));
            let texture = texture.unwrap();
            assert_eq!(delta.set.len(), 1);
            assert_eq!(delta.set[0].0, texture);
            assert_eq!(delta.set[0].1.image.size(), [3, 1]);
            texture
        });
        // The id does not tell whose texture it is.
        assert_eq!(textures[0], textures[1]);

        // From now on there is nothing to load, whichever context comes next.
        for ctx in [&contexts[0], &contexts[1], &contexts[0]] {
            let (texture, delta) = pass(ctx, Some(&picture));
            assert_eq!(texture, Some(textures[0]));
            assert!(delta.is_empty(), "{delta:?}");
        }

        drop(picture);
        for ctx in &contexts {
            let (_, delta) = pass(ctx, None);
            assert_eq!((delta.set.len(), delta.free), (0, vec![textures[0]]));
        }
    }

    #[test]
    fn a_picture_leaves_the_context_that_loaded_it_first() {
        let picture = picture(3);
        let contexts = [(); MAX_CONTEXTS + 1].map(|()| Context::default());
        for ctx in &contexts {
            pass(ctx, Some(&picture)).0.unwrap();
        }
        assert_eq!(picture.textures.lock().len(), MAX_CONTEXTS);

        // The first one had to go. It gets a new texture and frees the old one, the last one keeps
        // what it has.
        let (_, delta) = pass(&contexts[0], Some(&picture));
        assert_eq!((delta.set.len(), delta.free.len()), (1, 1));
        let (_, delta) = pass(&contexts[MAX_CONTEXTS], Some(&picture));
        assert!(delta.is_empty(), "{delta:?}");
    }

    #[test]
    fn a_texture_that_a_context_cannot_take_is_not_loaded() {
        let ctx = Context::default();
        let input = RawInput {
            max_texture_side: Some(1024),
            ..RawInput::default()
        };
        let mut loaded = [false; 2];
        let _ = ctx.run(input, |ctx| {
            loaded = [1024, 1025].map(|width| picture(width).texture(ctx).is_some());
        });
        assert_eq!(loaded, [true, false]);
    }

    #[test]
    fn a_picture_tells_nothing_but_its_size() {
        assert_eq!(format!("{:?}", picture(3)), "Picture(3x1)");
    }
}
