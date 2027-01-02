//! The arithmetic behind the charts: axes, ticks, number formats and the reduction of a long
//! recording to what a screen can show. Nothing in here needs a UI context.

/// Seconds and a value. A value that is not finite marks a gap.
pub(super) type Sample = (f64, f64);

/// The share of the value range left free beyond the data, so that a peak does not touch the edge.
const HEADROOM: f64 = 0.08;

/// Maps a range of values onto a stretch of the screen and back.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Axis {
    pub(super) min: f64,
    pub(super) max: f64,
    from: f32,
    to: f32,
}

impl Axis {
    /// `min` lies at `from` and `max` at `to`; a vertical axis runs from its bottom to its top.
    pub(super) fn new((min, max): (f64, f64), from: f32, to: f32) -> Self {
        let (min, max) = if max > min {
            (min, max)
        } else {
            // Without an extent, finding the place of a value would divide by zero.
            let room = (min.abs() * 1e-6).max(0.5);
            (min - room, min + room)
        };
        Self { min, max, from, to }
    }

    pub(crate) fn position(&self, value: f64) -> f32 {
        let share = (value - self.min) / (self.max - self.min);
        (f64::from(self.from) + share * f64::from(self.to - self.from)) as f32
    }

    /// The value at `position`. Beyond either end it is the value of that end.
    pub(crate) fn value(&self, position: f32) -> f64 {
        let length = f64::from(self.to - self.from);
        if length == 0.0 {
            return self.min;
        }
        let share = (f64::from(position - self.from) / length).clamp(0.0, 1.0);
        self.min + share * (self.max - self.min)
    }
}

/// Whether a sample can be drawn.
pub(super) fn is_real(sample: &Sample) -> bool {
    sample.0.is_finite() && sample.1.is_finite()
}

/// The time the samples cover, gaps at either end included. A recording whose first sample comes a
/// moment late counts from zero, so that the charts of one run line up.
pub(super) fn time_span(samples: &[Sample]) -> Option<(f64, f64)> {
    let start = samples.iter().map(|s| s.0).find(|time| time.is_finite())?;
    let end = samples
        .iter()
        .rev()
        .map(|s| s.0)
        .find(|time| time.is_finite())?;
    let from_zero = start > 0.0 && start <= 0.02 * end;
    Some((if from_zero { 0.0 } else { start }, end))
}

/// One sample of a column and its index, which also tells the samples of a column apart.
#[derive(Clone, Copy)]
struct Pick {
    index: usize,
    sample: Sample,
}

/// The samples that shape the line within one column.
struct Bucket {
    column: usize,
    first: Pick,
    lowest: Pick,
    highest: Pick,
    last: Pick,
}

impl Bucket {
    fn new(column: usize, pick: Pick) -> Self {
        Self {
            column,
            first: pick,
            lowest: pick,
            highest: pick,
            last: pick,
        }
    }

    fn add(&mut self, pick: Pick) {
        if pick.sample.1 < self.lowest.sample.1 {
            self.lowest = pick;
        }
        if pick.sample.1 > self.highest.sample.1 {
            self.highest = pick;
        }
        self.last = pick;
    }

    /// Appends the picked samples to `line` in the order they were taken, each of them once.
    fn finish(self, line: &mut Vec<Sample>) {
        let (earlier, later) = if self.lowest.index <= self.highest.index {
            (self.lowest, self.highest)
        } else {
            (self.highest, self.lowest)
        };
        let mut previous = None;
        for pick in [self.first, earlier, later, self.last] {
            if previous != Some(pick.index) {
                line.push(pick.sample);
                previous = Some(pick.index);
            }
        }
    }
}

/// Reduces samples to at most four per column: the first, the lowest, the highest and the last.
/// With columns no wider than the line, that looks the same as a line through every sample, so a
/// spike of a single frame survives however many frames share its column.
///
/// The result is one line per stretch without a gap. A gap that ends in the column it began in
/// would not show and does not split the line, which bounds the result by the number of columns
/// even when every other sample is missing.
pub(super) fn decimate(samples: &[Sample], span: Sample, columns: usize) -> Vec<Vec<Sample>> {
    decimate_with_gaps(samples, span, columns, |_| false)
}

/// Frame selections store the breaks separately from the valid points.
/// Keep these out of the chart path without copying all the raw intervals.
pub(super) fn decimate_with_gaps(
    samples: &[Sample],
    (start, end): (f64, f64),
    columns: usize,
    gap_before: impl Fn(usize) -> bool,
) -> Vec<Vec<Sample>> {
    let columns = columns.max(1);
    let per_second = if end > start {
        columns as f64 / (end - start)
    } else {
        0.0
    };

    let mut lines = Vec::new();
    let mut line = Vec::new();
    let mut open: Option<Bucket> = None;
    let mut gap = false;
    for (index, &sample) in samples.iter().enumerate() {
        if !is_real(&sample) {
            gap = true;
            continue;
        }
        gap |= gap_before(index);
        let pick = Pick { index, sample };
        let column = (((sample.0 - start) * per_second) as usize).min(columns - 1);
        match open.as_mut() {
            Some(bucket) if bucket.column == column => bucket.add(pick),
            _ => {
                if let Some(bucket) = open.replace(Bucket::new(column, pick)) {
                    bucket.finish(&mut line);
                    if gap {
                        lines.push(std::mem::take(&mut line));
                    }
                }
            }
        }
        gap = false;
    }
    if let Some(bucket) = open {
        bucket.finish(&mut line);
        lines.push(line);
    }
    lines
}

/// The lowest and the highest value of all lines.
pub(super) fn extremes(lines: &[Vec<Sample>]) -> Option<(f64, f64)> {
    let mut values = lines.iter().flatten().map(|sample| sample.1);
    let first = values.next()?;
    Some(values.fold((first, first), |(low, high), value| {
        (low.min(value), high.max(value))
    }))
}

/// The values a timeline shows, and whether they are measured from zero.
///
/// Durations, rates and shares only compare honestly from zero. Any other unit keeps zero as long
/// as the data reaches into the lower half of such an axis. Where it does not, as with most
/// temperatures, the axis closes in on the data instead.
pub(super) fn value_range(low: f64, high: f64, unit: &str) -> ((f64, f64), bool) {
    let smallest = low.abs().min(high.abs());
    let largest = low.abs().max(high.abs());
    let from_zero = ["ms", "%", "fps"]
        .iter()
        .any(|known| unit.eq_ignore_ascii_case(known))
        || (low <= 0.0 && high >= 0.0)
        || smallest <= 0.5 * largest;

    if from_zero {
        let (min, max) = (low.min(0.0), high.max(0.0));
        if max <= min {
            return ((0.0, 1.0), true);
        }
        let room = HEADROOM * (max - min);
        let min = if min < 0.0 { min - room } else { 0.0 };
        let max = if max > 0.0 { max + room } else { 0.0 };
        ((min, max), true)
    } else {
        // Equal values, give or take a rounding error, get a range around them.
        let span = high - low;
        let room = if span > 1e-6 * largest {
            HEADROOM * span
        } else {
            0.05 * largest
        };
        ((low - room, high + room), false)
    }
}

/// The smallest round step that divides `span` into at most `most` parts.
pub(super) fn nice_step(span: f64, most: usize) -> f64 {
    let smallest = span / most.max(1) as f64;
    if !smallest.is_normal() || smallest < 0.0 {
        return 1.0;
    }
    let magnitude = 10_f64.powi(smallest.log10().floor() as i32);
    // Below ten, 2.5 would only add a decimal to every label.
    let quarter = if magnitude >= 10.0 { 2.5 } else { 5.0 };
    [1.0, 2.0, quarter, 5.0, 10.0]
        .into_iter()
        .map(|factor| factor * magnitude)
        .find(|step| *step >= smallest * (1.0 - 1e-9))
        .unwrap_or(10.0 * magnitude)
}

/// [`nice_step`] for seconds: above five of them it takes the steps of a clock.
pub(super) fn time_step(span: f64, most: usize) -> f64 {
    const CLOCK: [f64; 12] = [
        10.0, 15.0, 20.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0,
    ];
    let smallest = span / most.max(1) as f64;
    if smallest <= 5.0 {
        return nice_step(span, most);
    }
    CLOCK
        .into_iter()
        .find(|step| *step >= smallest)
        .unwrap_or_else(|| 3600.0 * nice_step(span / 3600.0, most))
}

/// The multiples of `step` between `min` and `max`.
pub(super) fn ticks((min, max): (f64, f64), step: f64) -> Vec<f64> {
    /// More lines than any chart has room for; stops a step that does not fit its range.
    const LIMIT: f64 = 100.0;

    let first = (min / step - 1e-9).ceil();
    let count = (max / step + 1e-9).floor() - first;
    if !count.is_finite() || count < 0.0 {
        return Vec::new();
    }
    (0..=count.min(LIMIT) as u32)
        .map(|index| (first + f64::from(index)) * step)
        .collect()
}

/// How many decimals it takes to write the multiples of `step` in full.
pub(super) fn decimals(step: f64) -> usize {
    (0..6)
        .find(|&digits| {
            let scaled = step.abs() * 10_f64.powi(digits);
            (scaled - scaled.round()).abs() <= 1e-6 * scaled
        })
        .unwrap_or(6) as usize
}

/// A number with grouped thousands and a proper minus sign.
pub(super) fn number(value: f64, decimals: usize) -> String {
    let digits = format!("{:.decimals$}", value.abs());
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits.as_str(), ""));

    let mut text = String::with_capacity(digits.len() + 4);
    // A value that rounds to zero has no sign.
    if value < 0.0 && digits.contains(|digit: char| matches!(digit, '1'..='9')) {
        text.push('\u{2212}');
    }
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    if !fraction.is_empty() {
        text.push('.');
        text.push_str(fraction);
    }
    text
}

/// A number with its unit.
pub(super) fn quantity(value: f64, decimals: usize, unit: &str) -> String {
    let number = number(value, decimals);
    match unit {
        "" => number,
        "%" => number + unit,
        _ => format!("{number} {unit}"),
    }
}

/// A single reading, written as precisely as it is useful. Whole numbers lose their decimals,
/// except for durations, whose digits would jump about while the pointer moves along a line.
pub(super) fn reading(value: f64, unit: &str) -> String {
    let decimals = if value.fract() == 0.0 && !unit.eq_ignore_ascii_case("ms") {
        0
    } else if value.abs() < 100.0 {
        2
    } else if value.abs() < 1000.0 {
        1
    } else {
        0
    };
    quantity(value, decimals, unit)
}

/// Whether times up to `end` read better as `2:05` than as `125 s`.
pub(super) fn uses_clock(end: f64) -> bool {
    end >= 120.0
}

/// A time as `12.5 s`, or as `2:05` on a clock.
pub(super) fn time_text(seconds: f64, clock: bool, decimals: usize) -> String {
    if !clock {
        return quantity(seconds, decimals, "s");
    }
    // Counting in the smallest unit shown carries a rounded 59.99 over into the next minute.
    let per_second = 10_u64.pow(decimals as u32);
    let units = (seconds.abs() * per_second as f64).round() as u64;
    let (whole, fraction) = (units / per_second, units % per_second);
    let (hours, minutes, rest) = (whole / 3600, (whole / 60) % 60, whole % 60);

    let sign = if seconds < 0.0 && units > 0 {
        "\u{2212}"
    } else {
        ""
    };
    let mut text = if hours > 0 {
        format!("{sign}{hours}:{minutes:02}:{rest:02}")
    } else {
        format!("{sign}{minutes}:{rest:02}")
    };
    if decimals > 0 {
        text += &format!(".{fraction:0decimals$}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAP: f64 = f64::NAN;

    /// Samples ten milliseconds apart.
    fn frames(count: usize, value: impl Fn(usize) -> f64) -> Vec<Sample> {
        (0..count)
            .map(|index| (index as f64 * 0.01, value(index)))
            .collect()
    }

    #[test]
    fn a_single_spike_and_a_single_dip_survive_the_reduction() {
        let data = frames(200_000, |index| match index {
            50_001 => 0.5,
            123_456 => 95.0,
            _ => 8.0 + (index % 7) as f64 * 0.01,
        });
        let lines = decimate(&data, time_span(&data).unwrap(), 500);

        assert_eq!(lines.len(), 1);
        let line = &lines[0];
        assert!(line.len() <= 4 * 500, "{} points", line.len());
        assert!(line.contains(&data[50_001]));
        assert!(line.contains(&data[123_456]));
        assert!(line.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert_eq!((line.first(), line.last()), (data.first(), data.last()));
        assert_eq!(extremes(&lines), Some((0.5, 95.0)));
    }

    #[test]
    fn samples_with_a_column_of_their_own_are_all_kept() {
        let data = frames(10, |index| (index * index) as f64);
        assert_eq!(
            decimate(&data, time_span(&data).unwrap(), 100),
            vec![data.clone()]
        );
    }

    #[test]
    fn missing_values_split_the_line() {
        let data = [
            (0.0, GAP),
            (1.0, 1.0),
            (2.0, 2.0),
            (3.0, GAP),
            (4.0, 3.0),
            (5.0, GAP),
            (6.0, f64::INFINITY),
            (7.0, 4.0),
            (8.0, 5.0),
            (9.0, GAP),
        ];
        assert_eq!(
            decimate(&data, time_span(&data).unwrap(), 90),
            vec![
                vec![(1.0, 1.0), (2.0, 2.0)],
                vec![(4.0, 3.0)],
                vec![(7.0, 4.0), (8.0, 5.0)],
            ]
        );
    }

    #[test]
    fn gaps_narrower_than_a_column_do_not_multiply_the_lines() {
        let data = frames(100_000, |index| match index % 2 {
            0 => (index % 5) as f64,
            _ => GAP,
        });
        let lines = decimate(&data, time_span(&data).unwrap(), 100);
        assert!(lines.len() <= 100, "{} lines", lines.len());
        assert!(lines.iter().map(Vec::len).sum::<usize>() <= 400);
        assert_eq!(extremes(&lines), Some((0.0, 4.0)));
    }

    #[test]
    fn nothing_but_gaps_leaves_no_line() {
        let data = frames(50, |_| GAP);
        assert!(decimate(&data, time_span(&data).unwrap(), 10).is_empty());
        assert_eq!(extremes(&[]), None);
        assert_eq!(time_span(&[]), None);
        assert_eq!(time_span(&[(GAP, 1.0)]), None);
    }

    #[test]
    fn a_run_that_starts_a_moment_late_counts_from_zero() {
        assert_eq!(time_span(&[(0.3, 1.0), (60.0, 1.0)]), Some((0.0, 60.0)));
        assert_eq!(time_span(&[(20.0, 1.0), (30.0, 1.0)]), Some((20.0, 30.0)));
        assert_eq!(time_span(&[(-1.0, 1.0), (30.0, 1.0)]), Some((-1.0, 30.0)));
    }

    #[test]
    fn an_axis_maps_there_and_back_and_stops_at_its_ends() {
        let axis = Axis::new((10.0, 20.0), 100.0, 300.0);
        assert_eq!(axis.position(15.0), 200.0);
        assert_eq!(axis.value(200.0), 15.0);
        assert_eq!(axis.value(-50.0), 10.0);
        assert_eq!(axis.value(5000.0), 20.0);

        let upwards = Axis::new((0.0, 10.0), 200.0, 0.0);
        assert_eq!(upwards.position(0.0), 200.0);
        assert_eq!(upwards.position(2.5), 150.0);
        assert_eq!(upwards.value(50.0), 7.5);
    }

    #[test]
    fn an_axis_without_extent_stays_usable() {
        assert_eq!(Axis::new((7.0, 7.0), 0.0, 100.0).position(7.0), 50.0);
        assert!(
            Axis::new((1e17, 1e17), 0.0, 100.0)
                .position(1e17)
                .is_finite()
        );
        assert_eq!(Axis::new((0.0, 1.0), 5.0, 5.0).value(5.0), 0.0);
    }

    #[test]
    fn durations_rest_on_zero_and_temperatures_do_not() {
        let ((min, max), from_zero) = value_range(8.0, 34.0, "ms");
        assert!(from_zero && min == 0.0 && max > 34.0 && max < 40.0);

        let ((min, max), from_zero) = value_range(60.0, 70.0, "°C");
        assert!(!from_zero && min > 50.0 && min < 60.0 && max > 70.0);

        // A clock that idles low uses most of an axis from zero anyway.
        assert!(value_range(210.0, 2850.0, "MHz").1);

        let ((min, max), from_zero) = value_range(-3.0, 5.0, "ms");
        assert!(from_zero && min < -3.0 && max > 5.0);
    }

    #[test]
    fn equal_values_get_a_range_around_them() {
        assert_eq!(value_range(0.0, 0.0, "W"), ((0.0, 1.0), true));

        let ((min, max), from_zero) = value_range(16.67, 16.67, "ms");
        assert!(from_zero && min == 0.0 && max > 16.67);

        let ((min, max), from_zero) = value_range(65.0, 65.0, "°C");
        assert!(!from_zero && min < 64.0 && max > 66.0);

        let ((min, max), _) = value_range(-65.0, -65.0, "°C");
        assert!(min < -65.0 && max > -65.0);
    }

    #[test]
    fn steps_are_round() {
        assert_eq!(nice_step(18.0, 4), 5.0);
        assert_eq!(nice_step(0.9, 5), 0.2);
        assert_eq!(nice_step(108.0, 6), 20.0);
        assert_eq!(nice_step(1000.0, 4), 250.0);
        assert_eq!(nice_step(0.0, 4), 1.0);
        assert_eq!(nice_step(f64::NAN, 4), 1.0);

        assert_eq!(time_step(8.0, 8), 1.0);
        assert_eq!(time_step(60.0, 10), 10.0);
        assert_eq!(time_step(90.0, 6), 15.0);
        assert_eq!(time_step(900.0, 10), 120.0);
        assert_eq!(time_step(720_000.0, 10), 72_000.0);
    }

    #[test]
    fn ticks_are_the_multiples_inside_the_range() {
        assert_eq!(ticks((0.0, 18.0), 5.0), [0.0, 5.0, 10.0, 15.0]);
        assert_eq!(ticks((-1.0, 1.0), 0.5), [-1.0, -0.5, 0.0, 0.5, 1.0]);
        assert_eq!(ticks((61.2, 68.9), 2.0), [62.0, 64.0, 66.0, 68.0]);
        assert!(ticks((0.1, 0.2), 1.0).is_empty());
        assert!(ticks((0.0, f64::NAN), 1.0).is_empty());
        assert!(ticks((0.0, 1e12), 1.0).len() <= 101);
    }

    #[test]
    fn labels_have_the_decimals_their_step_needs() {
        for (step, expected) in [
            (250.0, 0),
            (5.0, 0),
            (0.5, 1),
            (0.2, 1),
            (0.25, 2),
            (0.001, 3),
        ] {
            assert_eq!(decimals(step), expected, "step {step}");
        }
    }

    #[test]
    fn numbers_are_grouped_and_signed() {
        assert_eq!(number(1_234_567.891, 1), "1,234,567.9");
        assert_eq!(number(999.96, 1), "1,000.0");
        assert_eq!(number(-1234.5, 1), "\u{2212}1,234.5");
        assert_eq!(number(-0.004, 2), "0.00");
        assert_eq!(quantity(25.0, 0, "%"), "25%");
        assert_eq!(quantity(25.0, 0, ""), "25");
        assert_eq!(reading(16.0, "ms"), "16.00 ms");
        assert_eq!(reading(65.0, "°C"), "65 °C");
        assert_eq!(reading(123.45, "W"), "123.5 W");
    }

    #[test]
    fn long_recordings_read_like_a_clock() {
        assert!(!uses_clock(60.0) && uses_clock(600.0));
        assert_eq!(time_text(12.5, false, 1), "12.5 s");
        assert_eq!(time_text(125.0, true, 0), "2:05");
        assert_eq!(time_text(59.996, true, 2), "1:00.00");
        assert_eq!(time_text(3725.25, true, 2), "1:02:05.25");
        assert_eq!(time_text(-5.0, true, 0), "\u{2212}0:05");
    }
}
