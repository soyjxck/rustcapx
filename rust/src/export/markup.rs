//! HTML and SVG in which text from a record can never become markup.

use std::fmt::{self, Display, Write};

/// A piece of a page. Markup only enters as a string literal and every other value is escaped, so
/// nothing a record holds can open a tag or end an attribute.
#[derive(Debug, Default)]
pub(super) struct Markup(String);

impl Markup {
    /// Adds markup that is part of the program.
    pub fn raw(&mut self, markup: &'static str) -> &mut Self {
        self.0.push_str(markup);
        self
    }

    /// Adds a value as text.
    pub fn text(&mut self, value: impl Display) -> &mut Self {
        // Writing to a string does not fail.
        let _ = write!(Escaped(&mut self.0), "{value}");
        self
    }

    /// Adds ` name="value"` to a tag that is still open.
    pub fn attr(&mut self, name: &'static str, value: impl Display) -> &mut Self {
        self.raw(" ").raw(name).raw("=\"").text(value).raw("\"")
    }

    /// Adds another piece as it is.
    pub fn append(&mut self, piece: Self) -> &mut Self {
        self.0.push_str(&piece.0);
        self
    }

    pub fn finish(self) -> String {
        self.0
    }
}

/// Escapes what is written through it for text and for quoted attributes alike.
struct Escaped<'a>(&'a mut String);

impl Write for Escaped<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for character in text.chars() {
            match character {
                '&' => self.0.push_str("&amp;"),
                '<' => self.0.push_str("&lt;"),
                '>' => self.0.push_str("&gt;"),
                '"' => self.0.push_str("&quot;"),
                '\'' => self.0.push_str("&#39;"),
                // HTML allows hardly any of them, and none means anything in a label.
                _ if character.is_control() => self.0.push(' '),
                _ => self.0.push(character),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_cannot_leave_their_place() {
        let mut piece = Markup::default();
        piece
            .raw("<p")
            .attr("class", "a\" onclick='x()")
            .raw(">")
            .text("</p><script>alert(1)</script> & \u{0}\u{1b}\n")
            .raw("</p>");
        assert_eq!(
            piece.finish(),
            "<p class=\"a&quot; onclick=&#39;x()\">&lt;/p&gt;&lt;script&gt;alert(1)&lt;/script&gt; \
             &amp;    </p>"
        );
    }

    #[test]
    fn pieces_are_joined_without_escaping_twice() {
        let mut inner = Markup::default();
        inner.raw("<b>").text("1 < 2").raw("</b>");
        let mut outer = Markup::default();
        outer.raw("<p>").append(inner).raw("</p>");
        assert_eq!(outer.finish(), "<p><b>1 &lt; 2</b></p>");
    }
}
