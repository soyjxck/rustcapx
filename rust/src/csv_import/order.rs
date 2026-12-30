//! The order of the frames, where PresentMon did not write them in the order of their presents.
//!
//! PresentMon writes a row when it knows what became of the frame, and counts its intervals from
//! the row before. So a saved table has the same late rows as the output of a live capture, with
//! stutters around them that never happened. [`Stream`] tells how they come about and puts them
//! right. The frames of a file take the same way, which makes them those of a live capture of the
//! same rows.
//!
//! This takes the time of every present. PresentMon 2.3.1 and later write it next to the start of
//! the CPU work, and for PresentMon 1 and the programs based on it, it is the only clock. Without
//! it nobody can tell where a late row belongs, and the intervals stay as they were written. So
//! they do if the table does not tell swap chains apart, whose presents do not follow each other.

use crate::capture::stream::Stream;
use crate::model::{Frame, StreamId};
use std::mem;

/// PresentMon 1 writes seconds with six decimals and milliseconds with three, both in steps of
/// 1 µs. A comparison takes up to five of these numbers, each off by half a step (ms).
const SECONDS_TOLERANCE_MS: f64 = 3e-3;

/// Puts late frames where they were presented and counts the intervals around them again. Returns
/// how many rows were late. `None` if none was, which leaves the frames as they are.
///
/// `presented` has the time of the present for every frame, as it is written, and NaN where a row
/// does not say it. `unit_ms` is the unit of these times. How far back a late frame can belong is
/// limited, see [`Stream`].
pub(super) fn restore(frames: &mut Vec<Frame>, presented: &[f64], unit_ms: f64) -> Option<usize> {
    if !presented.windows(2).any(|pair| pair[1] < pair[0]) {
        return None;
    }
    let mut stream = Stream::new(StreamId::default(), frames[0].time_s);
    if unit_ms > 1.0 {
        stream.tolerance_ms = SECONDS_TOLERANCE_MS;
    }
    stream.run.frames.reserve_exact(frames.len());
    let mut late = 0;
    for (frame, time) in mem::take(frames).into_iter().zip(presented) {
        let presented_ms = Some(time * unit_ms).filter(|ms| ms.is_finite());
        late += usize::from(stream.push(frame, presented_ms));
    }
    *frames = stream.run.frames;
    Some(late)
}
