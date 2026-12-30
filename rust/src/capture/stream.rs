//! The frames of one swap chain, in the order in which they were presented.
//!
//! PresentMon writes a row once it knows what became of the frame, and counts it from the row it
//! wrote before. Rows can change places. When a game leaves composition, builds before
//! CX-PresentMon 2.6.3 write its last composed frames backwards, and a composed frame can follow
//! one that was presented after it. At 60 FPS two such rows and the next one read 33.3, 0 and
//! 33.3 ms, which are two stutters that never happened.
//!
//! The rows also say when each frame was presented. So a late one goes where it belongs, and what
//! was counted from the wrong frame is counted again from these times. Nothing is estimated: a
//! value that they do not give is left as PresentMon wrote it, or left out if it cannot be right.

use crate::model::{Frame, FrameKind, Run, StreamId};
use std::mem;

/// How many frames back the place of a late one is looked for. PresentMon holds a frame back until
/// it was shown, which takes a few refreshes of the display.
const MAX_LATE_ROWS: usize = 1024;
/// PresentMon writes times with four decimals. What is calculated from them is off by less (ms).
const TOLERANCE_MS: f64 = 1e-3;

/// What PresentMon counts from frame to frame.
#[derive(Debug, Clone, Copy)]
enum Clock {
    Present,
    /// Only frames that were shown have a time on it.
    Display,
}

/// The frames of one swap chain, still on PresentMon's clock.
#[derive(Debug)]
pub(crate) struct Stream {
    pub run: Run,
    /// When the earliest and the latest frame started.
    pub first_s: f64,
    pub latest_s: f64,
    /// When the frames were presented, in ms since PresentMon began. NaN if the table has no such
    /// column.
    presented_ms: Vec<f64>,
    /// What to add to these times to get them on the clock of the starts. NaN if rows disagree.
    offset_ms: Option<f64>,
    /// For each clock the time of a late frame, as long as PresentMon counts the next row from it.
    late_ms: [Option<f64>; 2],
    /// How far off a result of these times can be. A saved table can have fewer decimals.
    pub tolerance_ms: f64,
}

impl Stream {
    pub fn new(id: StreamId, start_s: f64) -> Self {
        Self {
            run: Run {
                id,
                ..Default::default()
            },
            first_s: start_s,
            latest_s: start_s,
            presented_ms: Vec::new(),
            offset_ms: None,
            late_ms: [None; 2],
            tolerance_ms: TOLERANCE_MS,
        }
    }

    /// Files a frame and says whether its row came after that of a later frame.
    pub fn push(&mut self, frame: Frame, presented_ms: Option<f64>) -> bool {
        let starts_earlier = frame.time_s < self.latest_s;
        self.first_s = self.first_s.min(frame.time_s);
        self.latest_s = self.latest_s.max(frame.time_s);

        let place = match presented_ms {
            Some(presented_ms) => {
                self.compare_clocks(&frame, presented_ms);
                self.place_of(presented_ms)
            }
            None => self.run.frames.len(),
        };
        let is_late = place < self.run.frames.len();
        let follows_late = self.late_ms[Clock::Present as usize].is_some();
        self.run.frames.insert(place, frame);
        self.presented_ms
            .insert(place, presented_ms.unwrap_or(f64::NAN));
        self.recount(place, Clock::Present);
        self.recount(place, Clock::Display);
        if is_late || follows_late {
            self.sort_starts(place);
            return is_late;
        }
        starts_earlier
    }

    /// Drops the first frames, which nobody will ask for any more.
    pub fn forget_oldest(&mut self, count: usize) {
        self.run.frames.drain(..count);
        self.presented_ms.drain(..count);
    }

    /// The CPU works on a frame from its start until the call of the present, so a row with this
    /// time shows how far the two clocks are apart. That holds for miscounted rows, too.
    fn compare_clocks(&mut self, frame: &Frame, presented_ms: f64) {
        let Some(busy_ms) = frame.cpu_busy_ms.filter(|ms| *ms > 0.0) else {
            return;
        };
        let offset_ms = frame.time_s * 1e3 + busy_ms - presented_ms;
        let known_ms = self.offset_ms.unwrap_or(offset_ms);
        // Some games say themselves when they presented, which is not the time of the call.
        let agrees = (known_ms - offset_ms).abs() <= self.tolerance_ms;
        self.offset_ms = Some(if agrees { known_ms } else { f64::NAN });
    }

    /// The place after all frames that were not presented later.
    fn place_of(&self, presented_ms: f64) -> usize {
        let end = self.presented_ms.len();
        let oldest = end.saturating_sub(MAX_LATE_ROWS);
        let before = self.presented_ms[oldest..]
            .iter()
            .rposition(|time| time.is_nan() || *time <= presented_ms);
        match before {
            Some(index) => oldest + index + 1,
            None if oldest == 0 => 0,
            // No row is that late, so this one is something else. Its start decides in the end.
            None => end,
        }
    }

    /// Counts again what PresentMon counted from the wrong frame: the interval of the frame after a
    /// late one, which ran past it, and that of the next row, which begins at the late one.
    fn recount(&mut self, place: usize, clock: Clock) {
        let end = self.run.frames.len();
        let is_late = place + 1 < end;
        let counted_from = self.late_ms[clock as usize];
        if !is_late && counted_from.is_none() {
            return;
        }
        let Some(now) = self.time_ms(place, clock) else {
            return;
        };
        self.late_ms[clock as usize] = is_late.then_some(now);

        let oldest = place.saturating_sub(MAX_LATE_ROWS);
        let before = (oldest..place)
            .rev()
            .find_map(|index| self.time_ms(index, clock));
        let after = (place + 1..end).find_map(|index| Some((index, self.time_ms(index, clock)?)));
        let Some(before) = before else {
            return;
        };
        if let Some((next, after)) = after {
            // Only if the interval really is the one from the frame before, so that a column of
            // another meaning changes nothing.
            if (before..=after).contains(&now) && self.takes(next, clock, after - before) {
                self.set(next, clock, after - now);
                self.set(place, clock, now - before);
            }
        } else if let Some(from) = counted_from
            && self.takes(place, clock, now - from)
        {
            self.set(place, clock, now - before);
        }
    }

    /// When a frame was presented or shown. `None` if that did not happen or is not known.
    fn time_ms(&self, index: usize, clock: Clock) -> Option<f64> {
        let frame = &self.run.frames[index];
        let after_present_ms = match clock {
            Clock::Present => 0.0,
            Clock::Display => frame.until_displayed_ms?,
        };
        let time_ms = self.presented_ms[index] + after_present_ms;
        time_ms.is_finite().then_some(time_ms)
    }

    /// Whether the interval of a frame has this length.
    fn takes(&self, index: usize, clock: Clock, expected_ms: f64) -> bool {
        let frame = &self.run.frames[index];
        let interval_ms = match clock {
            Clock::Present => frame.present_ms,
            Clock::Display => frame.display_ms,
        };
        interval_ms.is_some_and(|ms| (ms - expected_ms).abs() <= self.tolerance_ms)
    }

    fn set(&mut self, index: usize, clock: Clock, interval_ms: f64) {
        let interval_ms = rounded(interval_ms);
        let frame = &mut self.run.frames[index];
        match clock {
            // Two rows with one time belong to one present, which has no interval in itself.
            Clock::Present => frame.present_ms = Some(interval_ms).filter(|ms| *ms > 0.0),
            Clock::Display => frame.display_ms = Some(interval_ms),
        }
    }

    /// A frame starts when the present before it has returned. PresentMon took the one it had
    /// written before, so around a late frame the right starts are there, but with other frames.
    fn sort_starts(&mut self, place: usize) {
        let frames = &mut self.run.frames;
        let mut last = place;
        while last + 1 < frames.len() && frames[last].time_s > frames[last + 1].time_s {
            swap_starts(&mut frames[last..=last + 1]);
            last += 1;
        }
        let mut first = last;
        let oldest = last.saturating_sub(MAX_LATE_ROWS);
        while first > oldest && frames[first - 1].time_s > frames[first].time_s {
            first -= 1;
            swap_starts(&mut frames[first..=first + 1]);
        }
        // The frame after a late one was counted from the wrong one in any case.
        let last = last.max(place + 1).min(frames.len() - 1);
        for index in first.min(place)..=last {
            self.remeasure(index);
        }
    }

    /// Replaces what PresentMon measured from a start that the frame may not have any more.
    fn remeasure(&mut self, index: usize) {
        let frame = &mut self.run.frames[index];
        // This compares the frame with others, whose starts can have been wrong as well.
        frame.animation_ms = None;
        let kind = FrameKind::of(frame);
        if matches!(kind, FrameKind::Generated | FrameKind::Repeated) {
            return; // The CPU has no part in it.
        }
        let called_ms = self.presented_ms[index] + self.offset_ms.unwrap_or(f64::NAN);
        let busy_ms = rounded(called_ms - frame.time_s * 1e3);
        frame.cpu_busy_ms = Some(busy_ms).filter(|ms| *ms > 0.0);
    }
}

fn swap_starts(pair: &mut [Frame]) {
    let [a, b] = pair else { return };
    mem::swap(&mut a.time_s, &mut b.time_s);
    mem::swap(&mut a.qpc_ms, &mut b.qpc_ms);
}

/// In the steps of PresentMon's times, which removes the noise that a difference of them has.
fn rounded(ms: f64) -> f64 {
    (ms * 1e4).round() / 1e4
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The performance counter when PresentMon began, in ms.
    const BEGAN_MS: f64 = 500_000.0;

    /// A present of a made-up game, in ms since PresentMon began.
    #[derive(Debug, Clone, Copy)]
    struct Present {
        called: f64,
        returned: f64,
        /// `None` if it never got to the display.
        shown: Option<f64>,
    }

    /// Presents with frame times that differ from each other.
    fn presents(count: usize, is_shown: fn(usize) -> bool) -> Vec<Present> {
        let mut called = 0.0;
        (0..count)
            .map(|index| {
                called += [16.0, 9.0, 21.0, 14.0, 18.0][index % 5];
                Present {
                    called,
                    returned: called + 0.5,
                    shown: is_shown(index).then_some(called + 25.0),
                }
            })
            .collect()
    }

    /// The rows PresentMon writes if it completes the presents in this order, each with the time of
    /// its present. A row is counted from the one before, whatever that is. The first present only
    /// gives the others something to count from.
    fn rows(presents: &[Present], order: &[usize]) -> Vec<(Frame, f64)> {
        let since = |from: f64, to: f64| rounded((to - from).max(0.0));
        let mut previous = presents[order[0]];
        let mut last_shown = previous.shown.unwrap_or_default();
        let mut rows = Vec::new();
        for present in order[1..].iter().map(|index| presents[*index]) {
            let start = previous.returned;
            let interval = since(previous.called, present.called);
            let frame = Frame {
                time_s: (BEGAN_MS + start) / 1e3,
                qpc_ms: Some(BEGAN_MS + start),
                present_ms: Some(interval).filter(|ms| *ms > 0.0),
                cpu_busy_ms: Some(since(start, present.called)),
                until_displayed_ms: present.shown.map(|shown| since(present.called, shown)),
                display_ms: present.shown.map(|shown| since(last_shown, shown)),
                ..Default::default()
            };
            rows.push((frame, present.called));
            last_shown = present.shown.unwrap_or(last_shown);
            previous = present;
        }
        rows
    }

    /// Files rows and counts the late ones.
    fn record(rows: impl IntoIterator<Item = (Frame, Option<f64>)>) -> (Stream, usize) {
        let mut stream = Stream::new(StreamId::default(), 0.0);
        let mut late = 0;
        for (frame, presented_ms) in rows {
            late += usize::from(stream.push(frame, presented_ms));
        }
        (stream, late)
    }

    /// Files rows of a table that says when each frame was presented.
    fn record_timed(rows: &[(Frame, f64)]) -> (Stream, usize) {
        let rows = rows.iter().cloned();
        record(rows.map(|(frame, called)| (frame, Some(called))))
    }

    fn intervals(frames: &[Frame]) -> Vec<Option<f64>> {
        frames.iter().map(|frame| frame.present_ms).collect()
    }

    #[test]
    fn rows_in_the_wrong_order_make_the_same_recording() {
        let choices: [fn(usize) -> bool; 3] = [
            |_| true,
            |index| index % 3 != 0,
            |index| !(3..=8).contains(&index),
        ];
        let in_order: Vec<usize> = (0..13).collect();
        for (order, late_rows) in [
            // Two frames change places, as when a game leaves composition.
            ([0, 1, 2, 4, 3, 5, 6, 7, 8, 9, 10, 11, 12], 1),
            // The same with more frames for each refresh of the display.
            ([0, 1, 2, 8, 7, 6, 5, 4, 3, 9, 10, 11, 12], 5),
            // One frame follows several later ones.
            ([0, 1, 2, 4, 5, 6, 3, 7, 8, 9, 10, 11, 12], 1),
            ([0, 1, 3, 2, 5, 4, 7, 6, 8, 9, 10, 11, 12], 3),
            ([0, 1, 2, 4, 6, 3, 5, 7, 8, 9, 10, 11, 12], 2),
        ] {
            for is_shown in choices {
                let presents = presents(13, is_shown);
                let (expected, none) = record_timed(&rows(&presents, &in_order));
                let (stream, late) = record_timed(&rows(&presents, &order));
                assert_eq!((none, late), (0, late_rows), "{order:?}");
                assert_eq!(stream.run.frames.len(), 12);
                assert_eq!(stream.run.frames, expected.run.frames, "{order:?}");
            }
        }
    }

    #[test]
    fn a_late_frame_that_was_shown_needs_no_interval_of_its_own() {
        // PresentMon can also leave the interval out that it cannot count backwards.
        let presents = presents(8, |_| true);
        let mut rows = rows(&presents, &[0, 1, 2, 4, 3, 5, 6, 7]);
        assert_eq!(rows[3].0.display_ms, Some(0.0));
        rows[3].0.display_ms = None;
        let (stream, _) = record_timed(&rows);
        let frames = stream.run.frames.iter();
        let shown: Vec<_> = frames.map(|frame| frame.display_ms).collect();
        let expected = [9.0, 21.0, 14.0, 18.0, 16.0, 9.0, 21.0].map(Some);
        assert_eq!(shown, expected);
    }

    #[test]
    fn a_pair_in_the_wrong_order_is_no_stutter() {
        // 60 FPS in the decimals PresentMon has.
        let presents: Vec<Present> = (0..7_i32)
            .map(|index| f64::from(index * 166_667) / 1e4)
            .map(|called| Present {
                called,
                returned: called + 0.1,
                shown: None,
            })
            .collect();
        let rows = rows(&presents, &[0, 1, 2, 4, 3, 5, 6]);
        // What the rows say, if they are taken as they come.
        let written: Vec<Frame> = rows.iter().map(|(frame, _)| frame.clone()).collect();
        let (single, double) = (Some(16.6667), Some(33.3334));
        assert_eq!(
            intervals(&written),
            [single, single, double, None, double, single]
        );

        let (stream, late) = record_timed(&rows);
        assert_eq!(late, 1);
        assert_eq!(intervals(&stream.run.frames), [single; 6]);
        let frames = &stream.run.frames;
        assert!(frames.is_sorted_by(|a, b| a.time_s < b.time_s));
    }

    #[test]
    fn no_frame_gets_a_cpu_time_that_nobody_measured() {
        let presents = presents(8, |_| true);
        // A generated frame has none, and it does not get one with its new place.
        let typed = |order: &[usize]| {
            let mut rows = rows(&presents, order);
            for ((frame, _), index) in rows.iter_mut().zip(&order[1..]) {
                if index % 2 == 1 {
                    frame.frame_type = Some("Intel XeSS-FG".into());
                    frame.cpu_busy_ms = Some(0.0);
                }
            }
            record_timed(&rows).0.run.frames
        };
        let expected = typed(&[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(typed(&[0, 1, 2, 4, 3, 5, 6, 7]), expected);

        // This game says itself when it presented, so the call does not tell its CPU time.
        let mut rows = rows(&presents, &[0, 1, 2, 4, 3, 5, 6, 7]);
        for (index, (frame, _)) in rows.iter_mut().enumerate() {
            frame.cpu_busy_ms = Some(5.0 + index as f64);
        }
        let (stream, _) = record_timed(&rows);
        let frames = stream.run.frames.iter();
        let kept: Vec<_> = frames.map(|frame| frame.cpu_busy_ms.is_some()).collect();
        assert_eq!(kept, [true, true, false, false, false, true, true]);
    }

    #[test]
    fn rows_in_order_stay_as_they_are() {
        let frame = |start_ms: f64, present_ms: f64| Frame {
            time_s: start_ms / 1e3,
            present_ms: Some(present_ms),
            cpu_busy_ms: Some(1.0),
            animation_ms: Some(0.5),
            ..Default::default()
        };
        let rows = [
            // A generated frame shares its start with the one beside it, or even its present.
            (frame(100.0, 9.9), 109.9),
            (frame(100.0, 0.1), 110.0),
            (frame(110.1, 9.9), 119.9),
            (frame(110.1, 9.9), 119.9),
            // The columns do not have to agree with each other.
            (frame(120.1, 7.0), 130.0),
        ];
        let (stream, late) = record_timed(&rows);
        assert_eq!(late, 0);
        assert_eq!(stream.run.frames, rows.map(|(frame, _)| frame));
    }

    #[test]
    fn a_time_of_another_meaning_changes_no_interval() {
        let mut rows = rows(&presents(8, |_| true), &[0, 1, 2, 4, 3, 5, 6, 7]);
        for (_, presented) in &mut rows {
            // Seconds, for example. The order is right all the same.
            *presented /= 1e3;
        }
        let (stream, late) = record_timed(&rows);
        assert_eq!(late, 1);
        rows.sort_by(|a, b| a.1.total_cmp(&b.1));
        let written: Vec<Frame> = rows.into_iter().map(|(frame, _)| frame).collect();
        assert_eq!(intervals(&stream.run.frames), intervals(&written));
    }

    #[test]
    fn without_the_time_of_the_presents_nothing_is_moved() {
        let rows = rows(&presents(8, |_| true), &[0, 1, 2, 4, 3, 5, 6, 7]);
        let written: Vec<Frame> = rows.into_iter().map(|(frame, _)| frame).collect();
        let (stream, late) = record(written.iter().map(|frame| (frame.clone(), None)));
        // The row after the late one starts before it.
        assert_eq!(late, 1);
        assert_eq!(stream.run.frames, written);
    }

    #[test]
    fn a_bounded_history_still_puts_late_rows_in_order() {
        let mut order: Vec<usize> = (0..40).collect();
        order.swap(30, 31);
        let rows = rows(&presents(40, |_| true), &order);
        let (whole, late) = record_timed(&rows);
        assert_eq!(late, 1);

        let (mut bounded, _) = record_timed(&rows[..25]);
        bounded.forget_oldest(20);
        for (frame, called) in &rows[25..] {
            bounded.push(frame.clone(), Some(*called));
        }
        assert_eq!(bounded.run.frames.len(), 19);
        assert_eq!(bounded.run.frames, whole.run.frames[20..]);
        assert_eq!(bounded.presented_ms, whole.presented_ms[20..]);
    }

    #[test]
    fn a_row_from_long_ago_is_not_looked_for_without_end() {
        let order: Vec<usize> = (0..MAX_LATE_ROWS + 50).collect();
        let rows = rows(&presents(order.len(), |_| true), &order);
        let (mut stream, _) = record_timed(&rows);
        let old = rows[3].0.clone();
        assert!(stream.push(old.clone(), Some(1.0)));
        // It counts as late and stays at the end, until the frames are sorted by their start.
        assert_eq!(stream.run.frames.last(), Some(&old));
        assert_eq!(stream.run.frames.len(), rows.len() + 1);
    }
}
