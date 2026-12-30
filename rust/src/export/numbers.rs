//! Numbers as text: rounded for people, exact for data files.

/// What a page shows where there is no number.
pub(super) const NONE: &str = "n/a";

/// A value with a fixed number of decimals.
pub(super) fn fixed(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return NONE.to_owned();
    }
    // Only a damaged record has such values. All their digits would tear a table apart.
    if value.abs() >= 1e9 {
        return format!("{value:.3e}");
    }
    let text = format!("{value:.decimals$}");
    // A tiny negative value rounds to "-0.0".
    let is_zero = text.bytes().all(|byte| matches!(byte, b'-' | b'0' | b'.'));
    if is_zero { text.replace('-', "") } else { text }
}

/// The decimals that suit a series up to `largest`: 1.085 V, 71.5 °C, 2850 MHz.
pub(super) fn decimals_for(largest: f64) -> usize {
    match largest {
        value if value >= 1000.0 => 0,
        value if value >= 10.0 => 1,
        _ => 3,
    }
}

/// A count with its thousands separated: 12,345.
pub(super) fn count(value: usize) -> String {
    let digits = value.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// A count with its noun: "1 frame", "1,200 frames".
pub(super) fn amount(value: usize, noun: &str) -> String {
    let plural = if value == 1 { "" } else { "s" };
    format!("{} {noun}{plural}", count(value))
}

/// A part of a whole in percent. A part that is neither nothing nor everything never reads as if
/// it were.
pub(super) fn share(part: usize, whole: usize) -> String {
    if whole == 0 {
        return NONE.to_owned();
    }
    let percent = 100.0 * part as f64 / whole as f64;
    if part > 0 && percent < 0.05 {
        "<0.1%".to_owned()
    } else if part < whole && percent >= 99.95 {
        ">99.9%".to_owned()
    } else {
        format!("{percent:.1}%")
    }
}

/// The shortest text that reads back as the same number, or nothing for a value that is no number.
/// Very large and very small ones use an exponent, which spreadsheets and parsers understand.
pub(super) fn exact(value: f64) -> String {
    if !value.is_finite() {
        String::new()
    } else if value == 0.0 || (1e-6..1e15).contains(&value.abs()) {
        format!("{value}")
    } else {
        format!("{value:e}")
    }
}

/// A result for a data file. Four decimals are finer than any of the measurements.
pub(super) fn rounded(value: f64) -> String {
    let scaled = (value * 1e4).round() / 1e4;
    // Adding 0 turns a negative zero into a positive one.
    exact(if scaled.is_finite() {
        scaled + 0.0
    } else {
        value
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_decimals_for_people() {
        assert_eq!(fixed(8.333, 2), "8.33");
        assert_eq!(fixed(-5.0, 1), "-5.0");
        assert_eq!(fixed(-0.04, 1), "0.0");
        assert_eq!(fixed(-0.0, 0), "0");
        assert_eq!(fixed(1e300, 2), "1.000e300");
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(fixed(value, 2), NONE);
        }
    }

    #[test]
    fn counts_and_shares() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1_000), "1,000");
        assert_eq!(count(12_345_678), "12,345,678");
        assert_eq!(amount(1, "frame"), "1 frame");
        assert_eq!(amount(1_200, "frame"), "1,200 frames");
        assert_eq!(share(1, 2), "50.0%");
        assert_eq!(share(0, 100_000), "0.0%");
        assert_eq!(share(1, 100_000), "<0.1%");
        assert_eq!(share(99_999, 100_000), ">99.9%");
        assert_eq!(share(100_000, 100_000), "100.0%");
        assert_eq!(share(0, 0), NONE);
    }

    #[test]
    fn exact_numbers_read_back_unchanged() {
        for value in [
            0.0,
            10.0,
            16.666_666_666_666_668,
            -5.25,
            1e-7,
            1.5e-300,
            123_456_789.123_456_78,
            9.007_199_254_740_992e15,
            f64::MAX,
        ] {
            let text = exact(value);
            assert_eq!(
                text.parse::<f64>().unwrap().to_bits(),
                value.to_bits(),
                "{text}"
            );
            assert!(text.len() < 26, "{text}");
        }
        assert_eq!(exact(f64::NAN), "");
        assert_eq!(exact(f64::INFINITY), "");
    }

    #[test]
    fn results_are_rounded_to_four_decimals() {
        assert_eq!(rounded(143.218_374_8), "143.2184");
        assert_eq!(rounded(10.0), "10");
        assert_eq!(rounded(-0.000_01), "0");
        assert_eq!(rounded(1e305), "1e305");
        assert_eq!(rounded(f64::NAN), "");
    }
}
