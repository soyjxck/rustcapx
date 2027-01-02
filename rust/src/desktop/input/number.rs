//! Numbers as people type them into a field.
use super::Desktop;
use crate::desktop::settings::read_rate;
use std::{borrow::Cow, fmt::Display, ops::RangeInclusive, str::FromStr};

/// Many keyboards have a comma on the number pad, and most of Europe writes one. It only stands for
/// a decimal point while the text has none.
fn decimal(text: &str) -> Cow<'_, str> {
    if text.contains('.') {
        text.into()
    } else {
        text.replace(',', ".").into()
    }
}

/// Reads a number with a point or a comma, and with spaces around it.
pub(in crate::desktop) fn number<T: FromStr>(text: &str) -> Option<T> {
    decimal(text).trim().parse().ok()
}

/// A number the way a field shows it: three decimals at most, and none that say nothing.
pub(in crate::desktop) fn short(value: f64) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

impl Desktop {
    /// The number that was typed into a field. For any other text, and for a number outside of the
    /// range, the user is told what the field takes and keeps the previous value.
    pub(in crate::desktop) fn typed_number<T: FromStr + PartialOrd + Display>(
        &mut self,
        text: &str,
        range: RangeInclusive<T>,
    ) -> Option<T> {
        let value = number(text).filter(|value| range.contains(value));
        if value.is_none() {
            let limits = [range.start(), range.end()].map(ToString::to_string);
            let lang = self.prefs.language;
            self.inform(lang.message("Enter a number from {} to {}.", limits));
        }
        value
    }

    /// The same for settings without decimals.
    pub(in crate::desktop) fn typed_whole(
        &mut self,
        text: &str,
        range: RangeInclusive<u64>,
    ) -> Option<u64> {
        let value = number(text).filter(|value| range.contains(value));
        if value.is_none() {
            let limits = [range.start(), range.end()].map(ToString::to_string);
            let lang = self.prefs.language;
            self.inform(lang.message("Enter a whole number from {} to {}.", limits));
        }
        value
    }

    /// The same for a frame rate, which can also be a fraction.
    pub(in crate::desktop) fn typed_rate(&mut self, text: &str) -> Option<f64> {
        let rate = read_rate(text).ok();
        if rate.is_none() {
            let lang = self.prefs.language;
            self.inform(lang.text("Enter 1 to 1000 FPS, for example 120, 59.94 or 60000/1001."));
        }
        rate
    }
}
