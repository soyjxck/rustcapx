//! The diagnostics in words. Every sentence states what was recorded and, where a number is easily
//! misread, how to read it. None names a cause.

use super::{Budget, BusyTime, Diagnostics, FrameKind};

/// Two cadences are only compared from this many intervals each.
const CADENCE_INTERVALS: usize = 30;

impl Diagnostics {
    /// Short facts for the user. The most important come first, because a view may only show the
    /// beginning: faults of the recording, which timing to go by, the target, the work behind it,
    /// and what was not recorded.
    pub fn insights(&self) -> Vec<String> {
        if self.rows == 0 {
            return vec!["No frames in this selection.".to_owned()];
        }
        [
            self.reversed_order(),
            self.missing_timestamps(),
            self.timeline_gap(),
            self.duplicates(),
            self.steadiness(),
            self.present_target(),
            self.display_target(),
            self.generated_frames(),
            self.untyped_generation(),
            self.work_over_target("GPU", self.gpu_busy_ms),
            self.work_over_target("CPU", self.cpu_busy_ms),
            self.longest_interval(),
            self.busy_shares(),
            self.application_work(),
            self.dropped_frames(),
            self.undisplayed_frames(),
            self.partial_latency(),
            self.shared_timestamps(),
            self.not_recorded(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn reversed_order(&self) -> Option<String> {
        let rows = self.reversed_timestamps;
        (rows > 0).then(|| {
            format!(
                "{} {} an earlier timestamp than the frame before: check the source before using ranges or time charts.",
                frames(rows),
                plural(rows, "has", "have"),
            )
        })
    }

    fn missing_timestamps(&self) -> Option<String> {
        let rows = self.invalid_timestamps;
        (rows > 0).then(|| {
            format!(
                "{} {} no usable timestamp; a selected range leaves such frames out.",
                frames(rows),
                plural(rows, "has", "have"),
            )
        })
    }

    fn timeline_gap(&self) -> Option<String> {
        let gap_ms = self.timeline_gap_ms?;
        // Stamping a frame at its start or at its present moves each end by up to one interval.
        if gap_ms.abs() <= 2.0 * self.slowest.first()?.present_ms {
            return None;
        }
        Some(if gap_ms > 0.0 {
            format!(
                "No present interval covers {} of the timeline: frames or readings are missing there.",
                duration(gap_ms),
            )
        } else {
            format!(
                "The present intervals add up to {} more than the timeline spans, so the two do not fit together.",
                duration(-gap_ms),
            )
        })
    }

    fn duplicates(&self) -> Option<String> {
        (self.duplicate_rows > 0).then(|| {
            format!(
                "The recording repeats {} with identical readings; every repeat counts as a frame of its own.",
                frames(self.duplicate_rows),
            )
        })
    }

    /// The mean steps of the present and the display intervals, if they clearly differ: by a factor
    /// of two, and by a tenth of the mean present interval so that tiny jitter does not count.
    fn differing_steps(&self) -> Option<(f64, f64)> {
        let present = self.present.step_ms?;
        let display = self.display.step_ms?;
        let difference = (present - display).abs();
        let clear = self.coverage.present.min(self.coverage.display) >= CADENCE_INTERVALS
            && difference >= present.min(display)
            && difference >= 0.1 * self.present.mean_ms?;
        clear.then_some((present, display))
    }

    fn steadiness(&self) -> Option<String> {
        let (present, display) = self.differing_steps()?;
        Some(if display < present {
            format!(
                "Display intervals change by {} from one to the next, present intervals by {}: judge smoothness by the display times.",
                duration(display),
                duration(present),
            )
        } else {
            format!(
                "Display intervals change by {} from one to the next, present intervals by only {}: the present times look smoother than the screen was.",
                duration(display),
                duration(present),
            )
        })
    }

    fn present_target(&self) -> Option<String> {
        self.against_target("present", self.present.budget.as_ref()?)
    }

    /// Only where the screen tells something else than the presents: a share of clearly late
    /// intervals that differs by at least 5 points.
    fn display_target(&self) -> Option<String> {
        let present = self.present.budget.as_ref()?;
        let display = self.display.budget.as_ref()?;
        if (clearly_over_pct(present) - clearly_over_pct(display)).abs() < 5.0 {
            return None;
        }
        self.against_target("display", display)
    }

    fn against_target(&self, stream: &str, budget: &Budget) -> Option<String> {
        let target = self.target()?;
        let over = budget.over_budget();
        let intervals = budget.within + over;
        if over == 0 {
            return Some(format!(
                "None of {} {stream} intervals is longer than {target}.",
                count(intervals),
            ));
        }
        let groups = [
            (budget.slightly_over, "by at most 10%"),
            (budget.over, "by up to 100%"),
            (budget.far_over, "by more than 100%"),
        ];
        let groups: Vec<_> = groups.into_iter().filter(|(rows, _)| *rows > 0).collect();
        let extent = match groups.as_slice() {
            [(_, extent)] => format!(", {extent}"),
            groups => {
                let parts: Vec<_> = groups
                    .iter()
                    .map(|(rows, extent)| format!("{} {extent}", count(*rows)))
                    .collect();
                format!(": {}", parts.join(", "))
            }
        };
        Some(format!(
            "{} of {} {stream} intervals ({}) {} longer than {target}{extent}.",
            count(over),
            count(intervals),
            percent(100.0 * over as f64 / intervals as f64),
            plural(over, "is", "are"),
        ))
    }

    /// "the 16.67 ms target (60 FPS)"
    fn target(&self) -> Option<String> {
        let fps = format!("{:.2}", self.target_fps?);
        let fps = fps.trim_end_matches('0').trim_end_matches('.');
        Some(format!(
            "the {} target ({fps} FPS)",
            duration(self.period_ms?)
        ))
    }

    fn generated_frames(&self) -> Option<String> {
        if self.generated == 0 {
            return None;
        }
        let types: Vec<_> = self
            .frame_types
            .iter()
            .filter(|entry| entry.kind == FrameKind::Generated)
            .map(|entry| format!("{:?}", entry.name))
            .collect();
        Some(format!(
            "{} of {} frames {} generated (typed {}), {} {} from the application.",
            count(self.generated),
            count(self.rows),
            plural(self.generated, "is", "are"),
            types.join(", "),
            count(self.application),
            plural(self.application, "comes", "come"),
        ))
    }

    /// Uneven presents over an even display look like frame generation. The frame types cannot
    /// settle it, so the application count must not pass for proof of the contrary.
    fn untyped_generation(&self) -> Option<String> {
        let (present, display) = self.differing_steps()?;
        (display < present && self.application == self.rows).then(|| {
            "Every frame carries the application label. This capture alone cannot rule out frame generation."
                .to_owned()
        })
    }

    fn work_over_target(&self, name: &str, mean_ms: Option<f64>) -> Option<String> {
        let mean_ms = mean_ms.filter(|ms| {
            self.period_ms
                .is_some_and(|period_ms| crate::analysis::exceeds_period(*ms, period_ms))
        })?;
        Some(format!(
            "{name} busy time averages {} per presented frame, more than {}.",
            duration(mean_ms),
            self.target()?,
        ))
    }

    fn longest_interval(&self) -> Option<String> {
        let longest = self.slowest.first()?;
        let over = match (self.period_ms, longest.over_ms) {
            (_, Some(over_ms)) => format!(", {} over the target", duration(over_ms)),
            (Some(_), None) => return None,
            (None, None) => String::new(),
        };
        Some(format!(
            "The longest present interval took {} at {:.2} s{over}.",
            duration(longest.present_ms),
            longest.time_s,
        ))
    }

    fn busy_shares(&self) -> Option<String> {
        let share = |name: &str, busy: &BusyTime| {
            let pct = busy.share_pct?;
            let base = if busy.rows == self.rows {
                String::new()
            } else {
                format!(" (on {} of {} frames)", count(busy.rows), count(self.rows))
            };
            Some(format!("{name} busy time {}{base}", percent(pct)))
        };
        let shares: Vec<_> = [share("GPU", &self.gpu), share("CPU", &self.cpu)]
            .into_iter()
            .flatten()
            .collect();
        (!shares.is_empty())
            .then(|| format!("Share of the time between presents: {}.", shares.join(", ")))
    }

    fn application_work(&self) -> Option<String> {
        let application_ms = self.gpu.application_ms?;
        let presented_ms = self.gpu_busy_ms?;
        (self.generated > 0).then(|| {
            format!(
                "GPU busy time averages {} per application frame, {} per presented frame.",
                duration(application_ms),
                duration(presented_ms),
            )
        })
    }

    fn dropped_frames(&self) -> Option<String> {
        (self.dropped > 0).then(|| {
            format!(
                "{} of {} frames ({}) {} dropped before reaching the display.",
                count(self.dropped),
                count(self.rows),
                percent(100.0 * self.dropped as f64 / self.rows as f64),
                plural(self.dropped, "was", "were"),
            )
        })
    }

    /// The PresentMon 2 columns have no dropped flag; there a missing display interval is the only
    /// sign. The first frame of a recording has none either, so a stray few are not worth a line.
    fn undisplayed_frames(&self) -> Option<String> {
        if self.coverage.display == 0 {
            return None;
        }
        let rows = self
            .rows
            .saturating_sub(self.coverage.display + self.dropped);
        (rows > 1 && rows * 1000 > self.rows).then(|| {
            format!(
                "{} of {} frames have no display interval and are not flagged as dropped; they may not have been shown.",
                count(rows),
                count(self.rows),
            )
        })
    }

    fn partial_latency(&self) -> Option<String> {
        let rows = self.coverage.latency;
        (rows > 0 && rows * 20 < self.rows * 19).then(|| {
            format!(
                "Latency was recorded for {} of {} frames; its mean describes only those.",
                count(rows),
                count(self.rows),
            )
        })
    }

    fn shared_timestamps(&self) -> Option<String> {
        let rows = self.repeated_timestamps.saturating_sub(self.duplicate_rows);
        (rows > 0).then(|| {
            format!(
                "{} {} the timestamp of the frame before, as the frames of a frame generation pair do.",
                frames(rows),
                plural(rows, "shares", "share"),
            )
        })
    }

    fn not_recorded(&self) -> Option<String> {
        let readings = [
            ("present intervals", self.coverage.present),
            ("display intervals", self.coverage.display),
            ("GPU busy time", self.coverage.gpu_busy),
            ("CPU busy time", self.coverage.cpu_busy),
            ("latency", self.coverage.latency),
            ("frame types", self.application + self.generated),
            ("dropped flags", self.coverage.dropped),
        ];
        let missing: Vec<_> = readings
            .into_iter()
            .filter(|(_, rows)| *rows == 0)
            .map(|(name, _)| name)
            .collect();
        (!missing.is_empty()).then(|| format!("Not recorded: {}.", missing.join(", ")))
    }
}

/// Share of the intervals that miss the target by more than the jitter of a capped frame rate.
fn clearly_over_pct(budget: &Budget) -> f64 {
    let intervals = budget.within + budget.over_budget();
    100.0 * (budget.over + budget.far_over) as f64 / intervals as f64
}

/// "1,234,567"
fn count(value: usize) -> String {
    let digits = value.to_string();
    let mut text = String::new();
    for (index, digit) in digits.char_indices() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn frames(rows: usize) -> String {
    format!("{} {}", count(rows), plural(rows, "frame", "frames"))
}

fn plural(value: usize, one: &'static str, many: &'static str) -> &'static str {
    if value == 1 { one } else { many }
}

fn duration(ms: f64) -> String {
    if ms < 1000.0 {
        format!("{ms:.2} ms")
    } else {
        format!("{:.2} s", ms / 1000.0)
    }
}

/// One decimal, but no "0.0%" for a few and no "100.0%" for almost all.
fn percent(pct: f64) -> String {
    if pct > 0.0 && pct < 0.05 {
        "<0.1%".to_owned()
    } else if (99.95..100.0).contains(&pct) {
        ">99.9%".to_owned()
    } else {
        format!("{pct:.1}%")
    }
}
