//! Which frames of a run the game rendered, as far as their labels tell.

use crate::model::{Frame, FrameKind, Run};

/// Whether the labels of a run tell its application frames from others. If not,
/// `Timing::Application` is the same as `Timing::Present`.
///
/// Missing labels tell nothing. And a run that is labelled "Application" throughout may still
/// contain generated frames: PresentMon labels only what the runtime or the driver reports. DLSS
/// frame generation, and on a GeForce that of FSR, is not among it.
/// [`presents_per_burst`](crate::analysis::presents_per_burst) can still show the pattern.
pub fn separates_application(run: &Run) -> bool {
    let own = own_kind(run);
    run.frames
        .iter()
        .any(|frame| is_labelled(frame) && FrameKind::of(frame) != own)
}

/// The frames that count as rendered by the game in a run whose labels separate them.
pub(super) fn application_frames(run: &Run) -> impl Iterator<Item = &Frame> {
    let own = own_kind(run);
    run.frames
        .iter()
        .filter(move |frame| FrameKind::of(frame) == own)
}

/// Rendered are the frames labelled "Application". Beside them a frame of unknown kind does not
/// count: older builds of CX-PresentMon wrote "Unknown" for generated FSR frames, and a new frame
/// generation has a new name. Where no frame is labelled "Application", those of unknown kind are
/// all that can be the game's.
fn own_kind(run: &Run) -> FrameKind {
    let named = run
        .frames
        .iter()
        .any(|frame| FrameKind::of(frame) == FrameKind::Application);
    if named {
        FrameKind::Application
    } else {
        FrameKind::Unknown
    }
}

/// Whether a frame has a label that says something, be it understood or not.
fn is_labelled(frame: &Frame) -> bool {
    let label = frame.frame_type.as_deref().unwrap_or_default().trim();
    !["", "NA", "NotSet", "Unspecified"]
        .iter()
        .any(|silent| label.eq_ignore_ascii_case(silent))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::testing::labelled;

    fn run(labels: &[&str]) -> Run {
        let rows: Vec<_> = labels.iter().map(|&label| (0.0, 10.0, label)).collect();
        labelled(&rows)
    }

    #[test]
    fn a_label_that_says_something_else_separates() {
        for (labels, application) in [
            (["Application", "Intel XeSS-FG"], 1),
            (["Application", "Repeated"], 1),
            (["Application", "Unknown"], 1),
            (["Application", "A new frame generation"], 1),
            // Only the generated frames have a label.
            (["", "AMD FSR-FG"], 1),
            (["AMD AFMF", "AMD AFMF"], 0),
        ] {
            let run = run(&labels);
            assert!(separates_application(&run), "{labels:?}");
            let count = application_frames(&run).count();
            assert_eq!(count, application, "{labels:?}");
        }
    }

    #[test]
    fn a_label_that_says_nothing_does_not_separate() {
        for labels in [
            ["Application", "Application"],
            ["Application", "NotSet"],
            ["Application", ""],
            ["Unknown", "Unknown"],
            ["", "NA"],
        ] {
            assert!(!separates_application(&run(&labels)), "{labels:?}");
        }
        assert!(!separates_application(&run(&[])));
        let unlabelled = Run {
            frames: vec![Frame::default(); 2],
            ..Run::default()
        };
        assert!(!separates_application(&unlabelled));
    }

    #[test]
    fn an_unlabelled_frame_does_not_count_in_a_separated_run() {
        let run = run(&["Application", "NotSet", "AMD AFMF", "Application"]);
        assert!(separates_application(&run));
        assert_eq!(application_frames(&run).count(), 2);
    }
}
