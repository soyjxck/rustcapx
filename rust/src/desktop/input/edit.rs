// Adapted from RustBurner. Copyright (c) 2026 Afterglow contributors.
// Distributed under the MIT license in rust/notices/RustBurner-MIT.txt.
//! Selection and edits use UTF-8 byte indices. GPUI's native text protocol uses UTF-16.
use std::{collections::VecDeque, ops::Range};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(crate) struct Buffer {
    multiline: bool,
    pub text: String,
    pub anchor: usize,
    pub head: usize,
    pub marked: Option<Range<usize>>,
    source: String,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
}

struct Snapshot {
    text: String,
    head: usize,
    anchor: usize,
}

impl Buffer {
    pub fn multiline() -> Self {
        Self {
            multiline: true,
            ..Self::default()
        }
    }
    fn normalize(&self, value: &str) -> String {
        if self.multiline {
            value
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .replace(|c: char| c.is_control() && c != '\n' && c != '\t', " ")
        } else {
            value.replace("\r\n", " ").replace(char::is_control, " ")
        }
    }
}

fn byte_at(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (i, ch) in text.char_indices() {
        if units >= utf16 {
            return i;
        }
        units += ch.len_utf16();
    }
    text.len()
}

impl Buffer {
    pub fn sync(&mut self, value: String) {
        // A refresh of the same source leaves an in-progress numeric draft alone.
        // An external change (e.g. resetting the draft) takes precedence.
        let value = if value.contains(char::is_control) {
            self.normalize(&value)
        } else {
            value
        };
        if value != self.source {
            self.source = value;
            self.revert();
        }
    }

    pub fn revert(&mut self) {
        self.text.clone_from(&self.source);
        self.select(self.text.len()..self.text.len());
        self.marked = None;
        self.undo.clear();
        self.redo.clear();
    }

    pub fn take_change(&mut self) -> Option<String> {
        if self.marked.is_some() || self.source == self.text {
            return None;
        }
        self.source.clone_from(&self.text);
        Some(self.text.clone())
    }

    pub fn utf16(&self, range: Range<usize>) -> Range<usize> {
        let at = |i| self.text[..i].encode_utf16().count();
        at(range.start)..at(range.end)
    }

    pub fn bytes(&self, range: Range<usize>) -> Range<usize> {
        let start = byte_at(&self.text, range.start);
        start..byte_at(&self.text, range.end).max(start)
    }

    pub fn selection(&self) -> Range<usize> {
        self.head.min(self.anchor)..self.head.max(self.anchor)
    }

    pub fn select(&mut self, range: Range<usize>) {
        self.anchor = range.start;
        self.head = range.end;
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            head: self.head,
            anchor: self.anchor,
        }
    }

    pub fn history(&mut self, redo: bool) {
        let previous = if redo {
            self.redo.pop()
        } else {
            self.undo.pop_back()
        };
        if let Some(state) = previous {
            if redo {
                self.undo.push_back(self.snapshot());
            } else {
                self.redo.push(self.snapshot());
            }
            self.text = state.text;
            self.head = state.head;
            self.anchor = state.anchor;
        }
    }

    pub fn replace(
        &mut self,
        range: Option<Range<usize>>,
        value: &str,
        marked: bool,
        selected: Option<Range<usize>>,
    ) {
        let target = range
            .map(|r| self.bytes(r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let at = target.start;
        let text = self.normalize(value);
        if self.marked.is_none() && self.text[target.clone()] != text {
            // All IME updates in one composition share the pre-composition snapshot.
            // Bound memory even for a very large clipboard paste.
            self.redo.clear();
            if self.text.len().max(text.len()) <= 64 * 1024 {
                if self.undo.len() == 32 {
                    self.undo.pop_front();
                }
                self.undo.push_back(self.snapshot());
            } else {
                self.undo.clear();
            }
        }
        self.text.replace_range(target, &text);
        let end = at + text.len();
        self.marked = (marked && !text.is_empty()).then_some(at..end);
        self.select(match selected {
            Some(r) => at + byte_at(&text, r.start)..at + byte_at(&text, r.end),
            None => end..end,
        });
    }

    pub fn click(&mut self, at: usize, count: usize, shift: bool) {
        if count >= 3 {
            self.select(0..self.text.len());
        } else if count == 2 {
            let word = self
                .text
                .split_word_bound_indices()
                .find(|(i, word)| at < i + word.len() || i + word.len() == self.text.len())
                .map(|(i, word)| i..i + word.len());
            self.select(word.unwrap_or(0..0));
        } else {
            self.head = at;
            if !shift {
                self.anchor = at;
            }
        }
    }

    pub fn navigate(&mut self, key: &str, by_word: bool, extend: bool) {
        let collapse = !extend && self.head != self.anchor;
        let text = self.text.as_str();
        self.head = match key {
            "home" => 0,
            "end" => text.len(),
            "left" if collapse => self.selection().start,
            "right" if collapse => self.selection().end,
            "left" if by_word => text[..self.head]
                .unicode_word_indices()
                .next_back()
                .map_or(0, |(i, _)| i),
            "right" if by_word => text[self.head..]
                .unicode_word_indices()
                .find(|(i, _)| *i > 0)
                .map_or(text.len(), |(i, _)| self.head + i),
            "left" => text[..self.head]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i),
            "right" => text[self.head..]
                .graphemes(true)
                .next()
                .map_or(text.len(), |s| self.head + s.len()),
            _ => return,
        };
        if !extend {
            self.anchor = self.head;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_edits_stay_local_and_are_published_once() {
        let mut b = Buffer::default();
        b.sync("+350".into());
        b.select(0..4);
        b.replace(None, "-", false, None);
        b.sync("+350".into());
        assert_eq!(b.text, "-");
        b.replace(None, "25.5", false, None);
        assert_eq!(b.take_change().as_deref(), Some("-25.5"));
        assert_eq!(b.take_change(), None);
        b.replace(None, "4", false, None);
        b.revert();
        assert_eq!(b.text, "-25.5");
        b.replace(None, "4", false, None);
        b.sync("0".into());
        assert_eq!(b.text, "0");
        assert_eq!(b.take_change(), None);
    }

    #[test]
    fn reversed_selection_and_deletion_keep_graphemes_whole() {
        let mut b = Buffer::default();
        b.sync("fan 👩‍🔧e\u{301}".into());
        b.navigate("left", false, true);
        assert_eq!(&b.text[b.selection()], "e\u{301}");
        b.navigate("left", false, true);
        b.replace(None, "A\r\nB", false, None);
        assert_eq!(b.text, "fan A B");
        b.click(1, 2, false);
        assert_eq!(&b.text[b.selection()], "fan");
        b.click(1, 3, false);
        assert_eq!(b.selection(), 0..b.text.len());
    }

    #[test]
    fn ime_offsets_are_utf16_relative_to_the_inserted_text() {
        let mut b = Buffer::default();
        b.sync("A🚀Z".into());
        assert_eq!(b.bytes(1..3), 1..5);
        assert_eq!(b.bytes(2..usize::MAX), 5..6);
        b.replace(Some(3..3), "⭐😀", true, Some(1..3));
        assert_eq!(&b.text[b.selection()], "😀");
        assert_eq!(b.utf16(b.selection()), 4..6);
        assert!(b.take_change().is_none());
        b.replace(None, "灯", false, None);
        assert_eq!(b.take_change().as_deref(), Some("A🚀灯Z"));
        b.history(false);
        assert_eq!(b.text, "A🚀Z");
        b.history(true);
        assert_eq!(b.text, "A🚀灯Z");
        b.sync("changed externally".into());
        b.history(false);
        assert_eq!(b.text, "changed externally");
    }
}
