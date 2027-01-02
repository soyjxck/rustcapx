//! Where the intervals of a series lie on its clock, and where none does.
//!
//! An interval has the time of its row, and that can be either end of it. Most sources stamp the
//! present, which ends the interval. PresentMon 2 and CapFrameX stamp the start of the CPU work on
//! the frame, when the present before it returned. There the interval begins at its row, unless
//! that present itself took the time. The frames of a frame generation group even share one start.
//!
//! No rule about the source is needed to tell these apart. Presents follow each other, so an
//! interval begins where the one before it ends. Its row and the next one only limit that.

/// Rows this close to each other share the start of their work. CapFrameX spreads equal times by
/// 0.1 ms.
const SAME_START_S: f64 = 1e-3;

/// The place of an interval.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placed {
    /// When the interval ends. These times never run backwards.
    pub end_s: f64,
    /// Whether frames are missing before it.
    pub after_hole: bool,
}

/// Lays the intervals of a [`series`](super::series) end to end.
///
/// The first interval, and the one after a hole, have no other to follow. They end at their row,
/// unless nothing else covers the time from there to the next one.
///
/// A hole is a time that no interval covers. It has to be longer than a slack for display times,
/// which wander against the clock of the frames, and for sources that only record a frame now and
/// then.
pub(crate) fn place(points: &[(f64, f64)]) -> impl Iterator<Item = Placed> + '_ {
    let spacing_s = match points {
        [first, .., last] => (last.0 - first.0).max(0.0) / (points.len() - 1) as f64,
        _ => 0.0,
    };
    let slack_s = 0.1 + 4.0 * spacing_s;
    let (mut time_s, mut end_s) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut next = 0;
    points.iter().map(move |&(own_s, ms)| {
        // A row out of order counts at the latest time before it.
        time_s = time_s.max(own_s);
        while next < points.len() && points[next].0 <= time_s + SAME_START_S {
            next += 1;
        }
        let following = points.get(next).copied();
        let length_s = ms / 1000.0;
        let before_s = end_s;

        let latest_s = following.map_or(f64::INFINITY, |(next_s, _)| next_s);
        end_s = (before_s + length_s).min(latest_s).max(time_s);
        let is_alone = end_s - length_s > before_s + slack_s;
        if is_alone && let Some((next_s, next_ms)) = following {
            let next_begins_s = next_s - next_ms / 1000.0;
            if next_begins_s > time_s + slack_s {
                end_s = (time_s + length_s).min(next_begins_s);
            }
        }
        Placed {
            end_s,
            after_hole: is_alone && before_s.is_finite(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A present of a made-up game: how long the CPU worked before the call and how long the call
    /// took, in ms.
    type Work = (f64, f64);

    /// The rows of these frames with the start of the CPU work, as PresentMon 2 stamps them, and
    /// the times of their presents.
    fn cpu_starts(frames: &[Work]) -> (Vec<(f64, f64)>, Vec<f64>) {
        let (mut start_ms, mut before_ms) = (0.0, -10.0);
        frames
            .iter()
            .map(|&(busy_ms, call_ms)| {
                let presented_ms = start_ms + busy_ms;
                let row = (start_ms / 1000.0, presented_ms - before_ms);
                before_ms = presented_ms;
                start_ms = presented_ms + call_ms;
                (row, presented_ms / 1000.0)
            })
            .unzip()
    }

    /// The same frames stamped at their presents.
    fn presented(rows: &[(f64, f64)], ends: &[f64]) -> Vec<(f64, f64)> {
        ends.iter()
            .zip(rows)
            .map(|(&end_s, row)| (end_s, row.1))
            .collect()
    }

    fn ends(points: &[(f64, f64)]) -> Vec<f64> {
        place(points).map(|placed| placed.end_s).collect()
    }

    fn holes(points: &[(f64, f64)]) -> Vec<usize> {
        let placed = place(points).enumerate();
        placed
            .filter(|(_, placed)| placed.after_hole)
            .map(|(index, _)| index)
            .collect()
    }

    /// Whether the places are right but for `slack_ms`, and never run backwards.
    #[track_caller]
    fn assert_ends(points: &[(f64, f64)], expected: &[f64], slack_ms: f64) {
        let found = ends(points);
        assert_eq!(found.len(), expected.len());
        assert!(found.is_sorted(), "{found:?}");
        for (index, (found, expected)) in found.iter().zip(expected).enumerate() {
            let off_ms = 1000.0 * (found - expected).abs();
            assert!(
                off_ms <= slack_ms + 1e-6,
                "{index}: {found} instead of {expected}"
            );
        }
    }

    /// Ordinary frames of about 9 ms.
    fn usual(count: u32) -> Vec<Work> {
        (0..count)
            .map(|index| (6.0 + f64::from(index % 4), 0.5 + f64::from(index % 3)))
            .collect()
    }

    #[test]
    fn a_source_that_stamps_the_present_is_taken_at_its_word() {
        for special in [(6.0, 1.0), (3000.0, 1.0), (7.0, 3000.0), (250.0, 250.0)] {
            let frames = [usual(300), vec![special; 2], usual(300)].concat();
            let (rows, presents) = cpu_starts(&frames);
            let rows = presented(&rows, &presents);
            assert_ends(&rows, &presents, 0.0);
            assert!(holes(&rows).is_empty(), "{special:?}");
        }
    }

    #[test]
    fn a_long_frame_lies_right_whether_its_work_or_its_present_took_the_time() {
        // All rows have the start of the work. Of the first freeze that is its begin, of the
        // second one its end.
        let freezes = [(3000.0, 1.0), (7.0, 3000.0)];
        let frames = [
            usual(300),
            vec![freezes[0]],
            usual(300),
            vec![freezes[1]],
            usual(300),
        ];
        let (rows, presents) = cpu_starts(&frames.concat());
        assert_ends(&rows, &presents, 9.0);
        assert!(holes(&rows).is_empty());
        // Also where the recording begins or ends with it.
        for frames in [
            [vec![freezes[0]], usual(300)],
            [usual(300), vec![freezes[0]]],
        ] {
            let (mut rows, presents) = cpu_starts(&frames.concat());
            rows[0].1 = frames[0][0].0;
            assert_ends(&rows, &presents, 9.0);
            assert!(holes(&rows).is_empty());
        }
    }

    #[test]
    fn rows_that_share_a_start_are_one_group() {
        // Three generated frames and the rendered one start together, here 0.1 ms apart as in a
        // file of CapFrameX or at the same time as PresentMon writes them.
        for spread_s in [1e-4, 0.0] {
            for freeze in [0, 40, 99] {
                let (mut rows, mut presents, mut start_s) = (Vec::new(), Vec::new(), 0.0);
                for group in 0..100 {
                    let work_ms = if group == freeze { 3000.0 } else { 40.0 };
                    let end_s = start_s + work_ms / 1000.0;
                    rows.push((start_s, work_ms - 0.3));
                    rows.extend([(start_s + spread_s, 0.1); 3]);
                    presents.extend([3e-4, 2e-4, 1e-4, 0.0].map(|early_s| end_s - early_s));
                    start_s = end_s;
                }
                assert_ends(&rows, &presents, 40.0);
                assert!(holes(&rows).is_empty(), "freeze in group {freeze}");
            }
        }
    }

    #[test]
    fn a_hole_is_found_beside_a_long_frame_as_well() {
        let frames = [usual(300), vec![(3000.0, 1.0)], usual(300)].concat();
        let (starts, presents) = cpu_starts(&frames);
        let ends_here = presented(&starts, &presents);
        for (rows, hole_s, slack_ms) in [(ends_here, 2.0, 0.0), (starts, 5.0, 9.0)] {
            // Before the long frame, right behind it and further away.
            for hole in [300, 301, 450] {
                let (mut rows, mut presents) = (rows.clone(), presents.clone());
                for (row, present_s) in rows.iter_mut().zip(&mut presents).skip(hole) {
                    row.0 += hole_s;
                    *present_s += hole_s;
                }
                assert_eq!(holes(&rows), [hole]);
                assert_ends(&rows, &presents, slack_ms);
            }
        }
    }

    #[test]
    fn what_contradicts_itself_stays_near_its_row() {
        let steady = || (0..1000).map(|index| (f64::from(index) * 0.01, 10.0));
        // One interval claims two seconds that other frames cover.
        let mut wrong: Vec<(f64, f64)> = steady().collect();
        wrong[500].1 = 2000.0;
        // Every row is there twice, or a second program presents once per second.
        let twice: Vec<(f64, f64)> = steady().flat_map(|row| [row; 2]).collect();
        let mut mixed: Vec<(f64, f64)> = steady().collect();
        mixed.extend((1..10).map(|second| (f64::from(second) + 0.005, 1000.0)));
        mixed.sort_by(|a, b| a.0.total_cmp(&b.0));
        // The clock starts again.
        let reset: Vec<(f64, f64)> = steady().chain(steady()).collect();
        for rows in [&wrong, &twice, &mixed] {
            let times: Vec<f64> = rows.iter().map(|row| row.0).collect();
            assert_ends(rows, &times, 20.0);
            assert!(holes(rows).is_empty());
        }
        assert!(ends(&reset).is_sorted() && holes(&reset).is_empty());
    }

    #[test]
    fn short_and_sparse_series_have_no_holes() {
        assert_eq!(place(&[]).count(), 0);
        let only = place(&[(2.0, 500.0)]).next();
        let expected = Placed {
            end_s: 2.0,
            after_hole: false,
        };
        assert_eq!(only, Some(expected));
        // A source that records a frame every second.
        let sparse: Vec<(f64, f64)> = (0..60).map(|second| (f64::from(second), 16.0)).collect();
        assert!(holes(&sparse).is_empty());
        // What took place before the recording is no hole in it.
        assert!(holes(&[(0.0, 900.0), (0.01, 10.0), (0.02, 10.0)]).is_empty());
    }
}
