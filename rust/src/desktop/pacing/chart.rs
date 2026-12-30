//! Measured wake-up lateness in the calling process. Keep the tallest
//! sample in each column even when testing a rate above the plot width.
use super::{PaceSample, Summary};
use crate::desktop::theme::*;
use egui::{Align2, FontId, Rect, Sense, Stroke, Ui, pos2, vec2};
use std::fmt::Write;

pub(super) fn table(s: &Summary, samples: &[PaceSample]) -> String {
    let mut out =
        String::from("Release\tPolicy\tTargetFPS\tIntervalMs\tWaitMs\tLatenessMs\tSkippedSlots\n");
    for (index, t) in samples.iter().enumerate() {
        writeln!(
            out,
            "{}\t{}\t{:.9}\t{:.6}\t{:.6}\t{:.6}\t{}",
            index + 1,
            s.policy.label(),
            s.target_fps,
            t.interval_ms,
            t.wait_ms,
            t.late_ms,
            t.skipped_slots
        )
        .expect("writing to a string");
    }
    out
}

fn peaks(
    samples: &[PaceSample],
    columns: usize,
) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
    let count = columns.min(samples.len());
    (0..count).map(move |col| {
        let first = samples.len() * col / count;
        let end = samples.len() * (col + 1) / count;
        let peak = (first..end)
            .max_by(|&a, &b| samples[a].late_ms.total_cmp(&samples[b].late_ms))
            .unwrap();
        (first, end, peak)
    })
}

pub(super) fn draw(ui: &mut Ui, s: &Summary, samples: &[PaceSample]) {
    let pal = colors(ui);
    if samples.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        section(ui, "Timer lateness");
        dot(ui, pal.trace);
        small(ui, format!("P99 {:.3} ms", s.p99_late_ms));
        dot(ui, pal.neutral);
        small(ui, format!("Worst {:.3} ms", s.peak_late_ms));
        dot(ui, pal.gold);
        small(ui, format!("{} skipped slots", s.skipped_slots));
    });
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 122.), Sense::hover());
    let p = ui.painter_at(rect);
    let upper = s.peak_late_ms.max(0.001) * 1.10;
    let plot = crate::plots::milliseconds_grid(&p, rect, upper);
    if plot.width() < 15. {
        return;
    }
    let font = FontId::proportional(12.);
    let y = |ms: f64| plot.bottom() - (ms / upper) as f32 * plot.height();
    let pointer = response.hover_pos().filter(|pt| plot.contains(*pt));
    let columns = (plot.width().floor() as usize).min(samples.len());
    let width = plot.width() / columns as f32;
    for (column, (first, end, peak)) in peaks(samples, columns).enumerate() {
        let left = plot.left() + width * column as f32;
        let right = left + width;
        let row = samples[peak];
        let skipped = samples[first..end].iter().any(|t| t.skipped_slots > 0);
        let color = if skipped { pal.gold } else { pal.neutral };
        let bar = Rect::from_min_max(
            pos2(left, y(row.late_ms).min(plot.bottom() - 0.7)),
            pos2(right - (width * 0.12).min(1.5), plot.bottom()),
        );
        p.rect_filled(bar, 0., color);
        if pointer.is_some_and(|pt| left <= pt.x && pt.x < right) {
            p.rect_stroke(
                Rect::from_x_y_ranges(left..=right, plot.y_range()),
                0.,
                Stroke::new(1_f32, pal.text),
                egui::StrokeKind::Inside,
            );
            response.clone().on_hover_ui(|ui|{
                if end-first > 1 {ui.label(format!("Peak of releases {}–{}",first+1,end));}
                ui.monospace(format!("Release {}\nInterval {:.4} ms\nWait     {:.4} ms\nLate     {:.4} ms\nSkipped  {} slots",
                    peak+1,row.interval_ms,row.wait_ms,row.late_ms,row.skipped_slots));
            });
        }
    }
    p.hline(
        plot.x_range(),
        y(s.p99_late_ms),
        Stroke::new(1.3_f32, pal.trace),
    );
    p.text(
        pos2(plot.left(), plot.bottom() + 6.),
        Align2::LEFT_TOP,
        "First release",
        font.clone(),
        pal.muted,
    );
    p.text(
        pos2(plot.right(), plot.bottom() + 6.),
        Align2::RIGHT_TOP,
        format!("Release {}", samples.len()),
        font,
        pal.muted,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pacer::Policy;

    #[test]
    fn narrow_plots_keep_the_peak_and_include_every_reading_once() {
        let mut samples = [PaceSample::default(); 17];
        samples[12].late_ms = 7.;
        for width in [1, 2, 4, 15, 17, 400] {
            let bins = peaks(&samples, width).collect::<Vec<_>>();
            assert_eq!(bins.len(), width.min(17));
            assert!(bins.iter().any(|&(_, _, peak)| peak == 12));
            assert!(bins.into_iter().flat_map(|(a, b, _)| a..b).eq(0..17));
        }
        assert_eq!(peaks(&[], 20).count(), 0);
    }

    #[test]
    fn a_reading_keeps_its_original_rate_and_policy_in_the_table() {
        let rows = [PaceSample {
            interval_ms: 10.125,
            wait_ms: 9.,
            late_ms: 0.125,
            skipped_slots: 0,
        }];
        let s =
            Summary::compute(100., Policy::Strict, [(10.125, 9., 0.125, 0)].into_iter()).unwrap();
        let data = table(&s, &rows);
        assert_eq!(
            data.lines().nth(1).unwrap(),
            "1\tStrict\t100.000000000\t10.125000\t9.000000\t0.125000\t0"
        );
        let ctx = egui::Context::default();
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| draw(ui, &s, &rows));
        });
        assert!(!output.shapes.is_empty());
    }
}
