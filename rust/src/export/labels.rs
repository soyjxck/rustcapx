//! The labels a shareable summary shows.
//!
//! A title, a program, a processor and a sensor are named by text from the record, and a summary is
//! of little use without those names. The text can hold anything, though: a folder with the name of
//! a person in it, a serial number, the name of the computer.

use crate::model::Session;
use serde_json::Value;
use std::cmp::Reverse;

/// Longer labels are cut. Two processors or graphics cards still fit.
const MAX_CHARS: usize = 120;

/// Entries of a record that name a person or a computer, in lower case and without separators.
/// `DeviceName` is what CapFrameX calls the name of the computer.
const PRIVATE_ENTRIES: [&str; 16] = [
    "account",
    "accountname",
    "computer",
    "computername",
    "devicename",
    "email",
    "host",
    "hostname",
    "machine",
    "machinename",
    "owner",
    "pcname",
    "serial",
    "serialnumber",
    "user",
    "username",
];

/// How deep the entries of a record are searched for names, and how many names are kept. Neither
/// limit is near what a real record has.
const MAX_DEPTH: usize = 16;
const MAX_NAMES: usize = 64;

pub(super) struct Labels {
    /// What the record says about its owner and computer, the longest first.
    private: Vec<String>,
}

impl Labels {
    pub fn new(session: &Session) -> Self {
        let mut private = Vec::new();
        let extras = session.runs.iter().map(|run| &run.extras);
        for entries in std::iter::once(&session.metadata).chain(extras) {
            for (entry, value) in entries {
                collect(entry, value, MAX_DEPTH, &mut private);
            }
        }
        private.sort();
        private.dedup();
        private.sort_by_key(|name: &String| Reverse(name.len()));
        Self { private }
    }

    /// What a summary may show of a text from the record, or `None` if nothing is left of it.
    pub fn clean(&self, text: &str) -> Option<String> {
        let mut label = without_location(&visible(text));
        for name in &self.private {
            label = mask(&label, name);
        }
        let label = shorten(&without_identifiers(&label), MAX_CHARS);
        (!label.is_empty()).then_some(label)
    }
}

/// Finds the names in an entry and in everything below it.
fn collect(entry: &str, value: &Value, depth: usize, private: &mut Vec<String>) {
    match value {
        Value::String(name) if is_private(entry) => {
            let name = visible(name);
            // One or two characters would blank out parts of ordinary labels.
            if name.chars().count() > 2 && private.len() < MAX_NAMES {
                private.push(name);
            }
        }
        Value::Array(values) if depth > 0 => {
            for value in values {
                collect(entry, value, depth - 1, private);
            }
        }
        Value::Object(entries) if depth > 0 => {
            for (entry, value) in entries {
                collect(entry, value, depth - 1, private);
            }
        }
        _ => {}
    }
}

fn is_private(entry: &str) -> bool {
    let name = entry.rsplit(['.', ':', '/']).next().unwrap_or(entry);
    let name: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|character| character.to_ascii_lowercase())
        .collect();
    PRIVATE_ENTRIES.contains(&name.as_str())
}

/// The text on one line, without characters that hide or reorder others.
fn visible(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    for character in text.chars().filter(|&character| !is_invisible(character)) {
        if character.is_whitespace() || character.is_control() {
            if !line.is_empty() && !line.ends_with(' ') {
                line.push(' ');
            }
        } else {
            line.push(character);
        }
    }
    line.truncate(line.trim_end().len());
    line
}

fn is_invisible(character: char) -> bool {
    matches!(
        character,
        '\u{ad}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}'
    )
}

/// Keeps the file name of a path and nothing of a web address.
///
/// No game, device or sensor has a backslash in its name. A slash is possible, as in "AMD / Intel",
/// so it only counts in a text with a word that starts a path.
fn without_location(text: &str) -> String {
    if let Some(scheme) = text.find("://") {
        let start = text[..scheme].rfind(' ').map_or(0, |space| space + 1);
        return format!("{}[link]", &text[..start]);
    }
    let starts_path = |word: &str| {
        word.starts_with("~/") || word.contains(":/") || (word.starts_with('/') && word.len() > 1)
    };
    let separators: &[char] = if text.split(' ').any(starts_path) {
        &['\\', '/']
    } else {
        &['\\']
    };
    let name = text.rsplit(separators).next().unwrap_or(text);
    name.trim().to_owned()
}

/// Blanks out a name wherever it stands as a word of its own, in any case.
fn mask(text: &str, name: &str) -> String {
    let mut masked = String::with_capacity(text.len());
    let mut rest = text;
    let mut in_word = false;
    while let Some(first) = rest.chars().next() {
        if !in_word && let Some(after) = after_name(rest, name) {
            masked.push_str("[private]");
            rest = after;
        } else {
            masked.push(first);
            rest = &rest[first.len_utf8()..];
            in_word = first.is_alphanumeric();
        }
    }
    masked
}

/// What follows `name` in a text that starts with it.
fn after_name<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = text.chars();
    for expected in name.chars() {
        let found = rest.next()?;
        if !found.to_lowercase().eq(expected.to_lowercase()) {
            return None;
        }
    }
    let after = rest.as_str();
    (!after.starts_with(char::is_alphanumeric)).then_some(after)
}

/// Blanks out words that look like an ID.
fn without_identifiers(text: &str) -> String {
    let separates = |character: char| {
        !(character.is_ascii_alphanumeric() || character == '-' || character == ':')
    };
    let mut clean = String::with_capacity(text.len());
    for piece in text.split_inclusive(separates) {
        let word = piece.trim_end_matches(separates);
        clean.push_str(if is_identifier(word) { "[id]" } else { word });
        clean.push_str(&piece[word.len()..]);
    }
    clean
}

/// Recognizes memory addresses, GUIDs, network addresses, account numbers and serial numbers, and
/// the names Windows gives a computer, such as `DESKTOP-AB12CD3`.
fn is_identifier(word: &str) -> bool {
    let is_hex = |text: &str| text.bytes().all(|byte| byte.is_ascii_hexdigit());
    let is_capital = |byte: u8| byte.is_ascii_uppercase() || byte.is_ascii_digit();
    if let Some(address) = word.strip_prefix("0x").or_else(|| word.strip_prefix("0X")) {
        return address.len() >= 6 && is_hex(address);
    }
    let code: String = word.chars().filter(char::is_ascii_alphanumeric).collect();
    let digits = code.bytes().filter(u8::is_ascii_digit).count();
    let is_number = code.len() >= 12 && digits > 0 && is_hex(&code);
    let is_serial = word.len() >= 12 && digits >= 5 && word.bytes().all(is_capital);
    let is_computer = word.split_once('-').is_some_and(|(kind, code)| {
        ["DESKTOP", "LAPTOP", "WIN"].contains(&kind)
            && (7..=11).contains(&code.len())
            && code.bytes().all(is_capital)
    });
    is_number || is_serial || is_computer
}

/// Cuts a text that is longer than `limit` characters and marks the cut.
pub(super) fn shorten(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(limit.saturating_sub(1)).collect();
    short.truncate(short.trim_end().len());
    short.push('…');
    short
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Metadata, Run};
    use serde_json::json;

    fn labels(metadata: Value) -> Labels {
        let metadata: Metadata = serde_json::from_value(metadata).unwrap();
        Labels::new(&Session {
            metadata,
            ..Session::default()
        })
    }

    fn clean(text: &str) -> String {
        labels(json!({})).clean(text).unwrap_or_default()
    }

    #[test]
    fn ordinary_names_stay_as_they_are() {
        for name in [
            "Cyberpunk 2077",
            "Baldur's Gate 3 – Vulkan",
            "AMD Ryzen 7 9800X3D 8-Core Processor",
            "Intel(R) Core(TM) i9-13900KF / AMD Ryzen 9 9950X3D",
            "NVIDIA GeForce RTX 4090",
            "GPU Memory Junction",
            "Core #13 Thread #2",
            "Samsung SSD 990 PRO 2TB",
            "DDR5-6000CL30 test",
            "WIN-RATE desktop-class",
            "AC/DC tribute",
            "CapFrameX-game.exe-2026-12-30T013300",
            "Hardware: Independent Flip",
            "게임.exe",
        ] {
            assert_eq!(clean(name), name);
        }
    }

    #[test]
    fn a_path_keeps_its_file_name_only() {
        for (path, name) in [
            (r"C:\Users\Jane Doe\Games\game.exe", "game.exe"),
            (r"\\fileserver\jane\captures\run 1.json", "run 1.json"),
            (r"Capture of C:\Users\Jane Doe\run.json", "run.json"),
            ("C:/Users/Jane Doe/run.json", "run.json"),
            ("/home/jane/run.json", "run.json"),
            ("~/captures/run.json", "run.json"),
            ("Capture /home/jane/run.json", "run.json"),
            ("C:\\\u{200b}Users\\jane\\game.exe", "game.exe"),
            (r"C:\Users\Jane Doe\", ""),
        ] {
            assert_eq!(clean(path), name, "{path}");
        }
    }

    #[test]
    fn nothing_of_a_web_address_is_left() {
        assert_eq!(clean("https://example.com/u/jane?token=1"), "[link]");
        assert_eq!(
            clean("Run from file:///C:/Users/Jane Doe/a.json"),
            "Run from [link]"
        );
    }

    #[test]
    fn identifiers_are_blanked_out() {
        for (text, expected) in [
            ("Swap chain 0x000001F2A3B4C5D0", "Swap chain [id]"),
            ("Drive (S5H9NS0N123456W)", "Drive ([id])"),
            (
                "{3F2504E0-4F89-11D3-9A0C-0305E82C3301} capture",
                "{[id]} capture",
            ),
            ("NIC 00:1A:2B:3C:4D:5E", "NIC [id]"),
            ("Steam 76561198000000000", "Steam [id]"),
            ("DESKTOP-AB12CD3, stock", "[id], stock"),
            ("on WIN-0A1B2C3D4E5", "on [id]"),
        ] {
            assert_eq!(clean(text), expected);
        }
    }

    #[test]
    fn names_the_record_gives_away_are_blanked_out() {
        let labels = labels(json!({
            "DeviceName": "JANE-PC",
            "sources": [{"metadata": {"Info": {"user_name": "Jane Doe"}}}],
            "Info.HostName": "PC",
            "GPU": "NVIDIA GeForce RTX 4090"
        }));
        let clean = |text: &str| labels.clean(text).unwrap();
        assert_eq!(
            clean("jane-pc, stock settings"),
            "[private], stock settings"
        );
        assert_eq!(clean("Tuned by JANE DOE"), "Tuned by [private]");
        // Part of another word, too short to be told from one, or no private entry.
        assert_eq!(clean("JANE-PC2"), "JANE-PC2");
        assert_eq!(clean("PC port"), "PC port");
        assert_eq!(clean("NVIDIA GeForce RTX 4090"), "NVIDIA GeForce RTX 4090");
    }

    #[test]
    fn names_in_the_extras_of_a_run_count_too() {
        let labels = Labels::new(&Session {
            runs: vec![Run {
                extras: Metadata::from([("MachineName".to_owned(), json!("workstation-7"))]),
                ..Run::default()
            }],
            ..Session::default()
        });
        assert_eq!(
            labels.clean("Workstation-7: run").unwrap(),
            "[private]: run"
        );
    }

    #[test]
    fn hidden_characters_and_line_breaks_are_removed() {
        assert_eq!(
            clean(" game\u{202e}gpj.\u{200b}exe\r\n\tsecond\u{0} "),
            "gamegpj.exe second"
        );
        assert_eq!(labels(json!({})).clean(" \u{feff}\n"), None);
    }

    #[test]
    fn long_labels_are_cut_between_characters() {
        let label = clean(&"é".repeat(500));
        assert_eq!(label.chars().count(), MAX_CHARS);
        assert!(label.ends_with('…'));
        assert_eq!(shorten("game", 4), "game");
        assert_eq!(shorten("a game", 3), "a…");
    }
}
