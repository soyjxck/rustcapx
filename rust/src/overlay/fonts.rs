//! Fonts of Windows for the characters that the built-in ones lack, such as those of Chinese,
//! Japanese and Korean labels in an imported design.
//!
//! A font is only read for a design that needs it, and then once: the file stays in memory, where
//! every artboard that draws such a design finds it. Without Windows there are none.

use epaint::text::{FontData, FontDefinitions};
use epaint::{FontFamily, FontId, Fonts};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

/// A file in the font folder of Windows, and which of its faces counts.
type File = (&'static str, u32);

/// Other alphabets, arrows and symbols. All of these files together have less than 10 MB. The last
/// two are one font, whose file depends on the version of Windows.
const SMALL: [File; 5] = [
    ("segoeui.ttf", 0),
    ("seguisym.ttf", 0),
    ("LeelawUI.ttf", 0),
    ("Nirmala.ttc", 0),
    ("Nirmala.ttf", 0),
];
/// Microsoft YaHei, Yu Gothic UI and Malgun Gothic. They take 14 to 20 MB each, so only their own
/// characters ask for them. The face for interfaces stands on the line of the built-in font.
const CHINESE: File = ("msyh.ttc", 0);
const JAPANESE: File = ("YuGothM.ttc", 1);
const KOREAN: File = ("malgun.ttf", 0);

/// The built-in fonts have everything below. Most designs need nothing else.
const FOREIGN: char = '\u{180}';
/// The smallest atlas that epaint makes. Looking up characters draws none of them.
const SMALLEST_ATLAS: usize = 1024;

/// A font of Windows. Copies share the file.
#[derive(Clone)]
pub(crate) struct SystemFont {
    name: &'static str,
    data: Arc<FontData>,
}

impl SystemFont {
    /// None if this PC does not have it.
    fn load((name, face): File) -> Option<Self> {
        static LOADED: Mutex<BTreeMap<&str, SystemFont>> = Mutex::new(BTreeMap::new());
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(font) = loaded.get(name) {
            return Some(font.clone());
        }
        let folder = PathBuf::from(std::env::var_os("SystemRoot")?).join("Fonts");
        let file = std::fs::read(folder.join(name)).ok()?;
        if !has_face(&file, face) {
            return None;
        }
        // epaint copies a font for every artboard unless it lives as long as the program.
        let font = Self {
            name,
            data: Arc::new(FontData {
                font: Cow::Borrowed(Box::leak(file.into_boxed_slice())),
                index: face,
                tweak: Default::default(),
            }),
        };
        loaded.insert(name, font.clone());
        Some(font)
    }

    fn add_to(&self, definitions: &mut FontDefinitions) {
        let data = Arc::clone(&self.data);
        definitions.font_data.insert(self.name.to_owned(), data);
        // After all others, so that whatever they have looks as always.
        let family = definitions.families.entry(FontFamily::Proportional);
        family.or_default().push(self.name.to_owned());
    }
}

impl std::fmt::Debug for SystemFont {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.name)
    }
}

/// Whether a file begins like a font with this face. epaint panics on one that is none.
fn has_face(file: &[u8], face: u32) -> bool {
    let number = |at: usize| {
        let bytes = file.get(at..)?.first_chunk()?;
        Some(u32::from_be_bytes(*bytes))
    };
    let start = if file.starts_with(b"ttcf") {
        number(12 + 4 * face as usize)
    } else {
        Some(0)
    };
    start.and_then(|start| number(start as usize)) == Some(0x0001_0000)
}

/// The built-in fonts followed by these.
pub(crate) fn definitions(fallback: &[SystemFont]) -> FontDefinitions {
    let mut definitions = FontDefinitions::default();
    for font in fallback {
        font.add_to(&mut definitions);
    }
    definitions
}

/// The names of fonts, to tell whether two lists are the same.
pub(crate) fn names(fonts: &[SystemFont]) -> impl Iterator<Item = &'static str> {
    fonts.iter().map(|font| font.name)
}

/// The fonts that some texts need besides the built-in ones, in the order in which to ask them, and
/// the characters that no font here has.
pub(crate) fn find<'text>(texts: impl Iterator<Item = &'text str>) -> (Vec<SystemFont>, String) {
    let mut characters: BTreeSet<char> = texts
        .flat_map(str::chars)
        .filter(|character| *character >= FOREIGN)
        .collect();
    if !characters.is_empty() {
        keep_missing(&mut characters, FontDefinitions::default());
    }
    let (mut east_asian, mut others): (BTreeSet<char>, BTreeSet<char>) =
        characters.into_iter().partition(|c| is_east_asian(*c));
    let mut fonts = Vec::new();
    search(&mut others, &SMALL, &mut fonts);
    let order = in_order(&east_asian);
    search(&mut east_asian, &order, &mut fonts);
    (fonts, others.into_iter().chain(east_asian).collect())
}

/// Adds every font that has characters which those before it lack, and takes these off the list.
fn search(characters: &mut BTreeSet<char>, files: &[File], fonts: &mut Vec<SystemFont>) {
    for &file in files {
        if characters.is_empty() {
            return;
        }
        let Some(font) = SystemFont::load(file) else {
            continue;
        };
        let wanted = characters.len();
        let mut alone = FontDefinitions::empty();
        font.add_to(&mut alone);
        keep_missing(characters, alone);
        if characters.len() < wanted {
            fonts.push(font);
        }
    }
}

/// Takes off the list what these fonts can draw.
fn keep_missing(characters: &mut BTreeSet<char>, definitions: FontDefinitions) {
    let mut fonts = Fonts::new(SMALLEST_ATLAS, Default::default(), definitions);
    characters.retain(|character| !fonts.has_glyph(&FontId::default(), *character));
}

/// Chinese, Japanese and Korean write many of the same characters in different ways, so the
/// language of a design goes first. Kana and Hangul tell it.
fn in_order(characters: &BTreeSet<char>) -> [File; 3] {
    if characters.range('\u{3041}'..='\u{30FF}').next().is_some() {
        [JAPANESE, CHINESE, KOREAN]
    } else if characters.range('\u{AC00}'..='\u{D7A3}').next().is_some() {
        [KOREAN, CHINESE, JAPANESE]
    } else {
        [CHINESE, JAPANESE, KOREAN]
    }
}

fn is_east_asian(character: char) -> bool {
    matches!(
        character,
        '\u{1100}'..='\u{11FF}'
            | '\u{2E80}'..='\u{A4CF}'
            | '\u{A960}'..='\u{A97F}'
            | '\u{AC00}'..='\u{D7FF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE30}'..='\u{FE4F}'
            | '\u{FF00}'..='\u{FFEF}'
            | '\u{20000}'..='\u{3FFFF}'
    )
}

/// Whether letters of this kind join, stack or run from right to left. epaint sets them one by one
/// from the left, whatever font they come from.
pub(crate) fn needs_shaping(character: char) -> bool {
    matches!(
        character,
        '\u{590}'..='\u{DFF}'
            | '\u{F00}'..='\u{109F}'
            | '\u{1780}'..='\u{18AF}'
            | '\u{FB1D}'..='\u{FDFF}'
            | '\u{FE70}'..='\u{FEFC}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(texts: &[&str]) -> (Vec<&'static str>, String) {
        let (fonts, missing) = find(texts.iter().copied());
        (names(&fonts).collect(), missing)
    }

    #[test]
    fn built_in_characters_need_no_font_of_windows() {
        let texts = [
            "GPU  /  RTX 50 × °C",
            "Кадры Ελληνικά äöüß Ł",
            "★ ▶ ⚡ ≥ … –",
        ];
        assert_eq!(found(&texts), (vec![], String::new()));
    }

    #[test]
    fn every_other_character_has_a_font_or_is_named() {
        // The last one is a place that no font fills.
        let texts = [
            "帧时间",
            "프레임 타임",
            "フレーム時間",
            "→ ①",
            "ไทย",
            "\u{378}",
        ];
        let (fonts, missing) = find(texts.into_iter());
        assert!(missing.contains('\u{378}'));
        let mut all = Fonts::new(SMALLEST_ATLAS, Default::default(), definitions(&fonts));
        for character in texts.concat().chars() {
            let is_drawn = all.has_glyph(&FontId::default(), character);
            assert_ne!(is_drawn, missing.contains(character), "{character:?}");
        }
        // Loading the same fonts again reads no file.
        let (again, _) = find(texts.into_iter());
        let is_shared = |(a, b): (&SystemFont, &SystemFont)| Arc::ptr_eq(&a.data, &b.data);
        assert!(fonts.iter().zip(&again).all(is_shared));
    }

    #[test]
    fn the_language_of_a_design_decides_who_draws_shared_characters() {
        let first = |text: &str| in_order(&text.chars().collect())[0];
        assert_eq!(first("平均フレームレート"), JAPANESE);
        assert_eq!(first("平均 프레임"), KOREAN);
        assert_eq!(first("平均帧率"), CHINESE);
    }

    #[test]
    fn symbols_do_not_load_a_large_font() {
        let (fonts, _) = found(&["→ ✓ ▲"]);
        for (large, _) in [CHINESE, JAPANESE, KOREAN] {
            assert!(!fonts.contains(&large), "{fonts:?}");
        }
    }

    #[test]
    fn a_file_that_is_no_font_is_not_used() {
        let single = [0, 1, 0, 0, 0, 9];
        assert!(has_face(&single, 0));
        let mut collection = b"ttcf\0\x02\0\0\0\0\0\x02\0\0\0\x14\0\0\0\x15".to_vec();
        collection.extend([0, 1, 0, 0]);
        assert!(has_face(&collection, 0));
        // The second face begins elsewhere, and there is no third one.
        assert!(!has_face(&collection, 1) && !has_face(&collection, 2));
        for broken in [&b""[..], b"\0\x01\0", b"MZ\x90\0\0\0", b"ttcf"] {
            assert!(!has_face(broken, 0));
        }
    }
}
