//! Native frame-interval and timer charts. A narrow plot retains the peak
//! lateness and every skipped-slot warning in each group of releases.
use super::{PaceSample, Summary, caption};
use crate::{
    desktop::ui::*,
    pacer::SimulatedFrame,
    plots::{Chart, bubble},
};
use gpui::{
    App, Bounds, Div, HitboxBehavior, Hsla, Pixels, Point, Window, canvas, div, fill, point,
    prelude::*, size,
};
use std::{fmt::Write, sync::Arc};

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

fn plot(
    id: &'static str,
    description: String,
    count: usize,
    maximum: f64,
    height: f32,
    paint: impl FnOnce(Chart, Option<Point<Pixels>>, Palette, &mut Window, &mut App) + 'static,
) -> Div {
    if count == 0 {
        return div();
    }
    div().w_full().flex_none().child(
        div()
            .id(id)
            .role(gpui::Role::Image)
            .aria_label(description)
            .w_full()
            .on_mouse_move(|_, w, _| w.refresh())
            .on_hover(|_, w, _| w.refresh())
            .child(
                canvas(
                    |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
                    move |bounds, hit, w, cx| {
                        let Some(chart) = Chart::new(bounds, (0., count as f64), (0., maximum))
                        else {
                            return;
                        };
                        let pal = colors(cx);
                        chart.grid("ms", pal, w, cx);
                        let at = w.mouse_position();
                        let pointer = (hit.is_hovered(w) && chart.rect.contains(&at)).then_some(at);
                        paint(chart, pointer, pal, w, cx);
                    },
                )
                .w_full()
                .h(px(height)),
            ),
    )
}

fn line(chart: Chart, ms: f64, thickness: f32, color: Hsla, w: &mut Window) {
    let at = chart.at(0., ms) - point(px(0.), px(thickness * 0.5));
    w.paint_quad(fill(
        Bounds::new(at, size(chart.rect.size.width, px(thickness))),
        color,
    ));
}

pub(super) fn frames(frames: Vec<SimulatedFrame>, summary: &Summary, first: usize) -> Div {
    let budget = summary.budget_ms;
    let count = frames.len();
    let description = format!(
        "{count} simulated frames, {budget:.3} ms budget, {:.3} ms worst miss",
        summary.peak_late_ms
    );
    let maximum = frames.iter().map(|f| f.interval_ms).fold(budget, f64::max) * 1.1;
    plot(
        "pace-frame-intervals",
        description,
        count,
        maximum,
        195.,
        move |chart, pointer, pal, w, cx| {
            let width = chart.rect.size.width / count as f32;
            let inset = (width * 0.115).min(px(1.8));
            let mut detail = None;
            let mut next_tick = chart.rect.left() - px(68.);
            for (i, f) in frames.iter().enumerate() {
                let left = chart.rect.left() + width * i as f32;
                let right = left + width;
                let focused = pointer.is_some_and(|at| left <= at.x && at.x < right);
                let strength = if focused {
                    1.
                } else if pointer.is_some() {
                    0.55
                } else {
                    0.89
                };
                let mut span = |from: f64, to: f64, color: Hsla| {
                    if to > from {
                        let bounds = Bounds::from_corners(
                            point(left + inset, chart.at(0., to).y),
                            point(right - inset, chart.at(0., from).y),
                        );
                        w.paint_quad(fill(bounds, color.opacity(strength)).corner_radii(px(1.)));
                    }
                };
                span(
                    0.,
                    f.work_ms,
                    if f.late_ms > 0.000_001 {
                        pal.gold
                    } else {
                        pal.muted
                    },
                );
                span(f.work_ms, f.interval_ms, pal.accent);
                if i == 0 || (i + 1) % 24 == 0 || (i + 1 == count && count % 24 > 8) {
                    // Keep long indices from the end of a recording inside the plot.
                    let text = (first + i + 1).to_string();
                    let half = px(3.8 * text.len() as f32);
                    let center = (left + width * 0.5).min(chart.rect.right() + px(33.) - half);
                    if center - half >= next_tick {
                        let x = f32::from(center - chart.rect.left()) / f32::from(width);
                        chart.tick(x as f64, text, pal, w, cx);
                        next_tick = center + half + px(8.);
                    }
                }
                if focused {
                    chart.highlight((i as f64, (i + 1) as f64), pal.text, w);
                    detail = Some(format!(
                        "Frame {}  ·  Work {:.3} ms  ·  Wait {:.3} ms  ·  Total {:.3} ms  ·  Late {:.3} ms  ·  Skipped {} slots",
                        first + i + 1,
                        f.work_ms,
                        f.wait_ms,
                        f.interval_ms,
                        f.late_ms,
                        f.skipped_slots
                    ));
                }
            }
            line(chart, budget, 2.6, pal.panel.opacity(0.78), w);
            line(chart, budget, 1.1, pal.text, w);
            let end = chart.at(count as f64, budget) - point(px(2.5), px(2.5));
            w.paint_quad(
                fill(Bounds::new(end, size(px(5.), px(5.))), pal.text).corner_radii(px(2.5)),
            );
            if let (Some(at), Some(text)) = (pointer, detail) {
                bubble(chart.rect, at, text, pal, w, cx);
            }
        },
    )
}

struct ReleaseBar {
    first: usize,
    end: usize,
    peak: usize,
    skipped: bool,
    height: f32,
}

fn release_bars(
    samples: &[PaceSample],
    columns: usize,
    upper: f64,
    height: f32,
) -> impl Iterator<Item = ReleaseBar> + '_ {
    peaks(samples, columns).map(move |(first, end, peak)| ReleaseBar {
        first,
        end,
        peak,
        skipped: samples[first..end].iter().any(|t| t.skipped_slots > 0),
        height: ((samples[peak].late_ms / upper) as f32 * height).max(0.7),
    })
}

pub(super) fn timer(s: &Summary, samples: Arc<[PaceSample]>, pal: Palette) -> Div {
    let count = samples.len();
    let upper = s.peak_late_ms.max(0.001) * 1.10;
    let p99 = s.p99_late_ms;
    let header = row()
        .flex_wrap()
        .child(heading("Timer lateness", pal))
        .child(label(format!("P99 {p99:.3} ms"), 13., pal.accent))
        .child(caption(format!("Worst {:.3} ms", s.peak_late_ms), pal))
        .child(label(
            format!("{} skipped slots", s.skipped_slots),
            13.,
            pal.gold,
        ));
    let description = format!(
        "{count} timer releases, P99 {p99:.3} ms, worst {:.3} ms",
        s.peak_late_ms
    );
    let bars = plot(
        "pace-timer-lateness",
        description,
        count,
        upper,
        142.,
        move |chart, pointer, pal, w, cx| {
            let columns = (f32::from(chart.rect.size.width).floor() as usize).min(count);
            let width = chart.rect.size.width / columns as f32;
            let mut detail = None;
            for (column, bar) in
                release_bars(&samples, columns, upper, chart.rect.size.height.into()).enumerate()
            {
                let left = chart.rect.left() + width * column as f32;
                let right = left + width;
                let bounds = Bounds::from_corners(
                    point(left, chart.rect.bottom() - gpui::px(bar.height)),
                    point(right - (width * 0.12).min(px(1.5)), chart.rect.bottom()),
                );
                w.paint_quad(fill(bounds, if bar.skipped { pal.gold } else { pal.muted }));
                if pointer.is_some_and(|at| left <= at.x && at.x < right) {
                    let scale = count as f64 / columns as f64;
                    chart.highlight(
                        (column as f64 * scale, (column + 1) as f64 * scale),
                        pal.text,
                        w,
                    );
                    let group = if bar.end - bar.first > 1 {
                        format!("Peak of releases {}–{}  ·  ", bar.first + 1, bar.end)
                    } else {
                        String::new()
                    };
                    let row = samples[bar.peak];
                    detail = Some(format!(
                        "{group}Release {}  ·  Interval {:.4} ms  ·  Wait {:.4} ms  ·  Late {:.4} ms  ·  Skipped {} slots",
                        bar.peak + 1,
                        row.interval_ms,
                        row.wait_ms,
                        row.late_ms,
                        row.skipped_slots
                    ));
                }
            }
            line(chart, p99, 1.3, pal.accent, w);
            if chart.rect.size.width > px(140.) {
                chart.tick(0., "First release".into(), pal, w, cx);
                let offset = 16. * count as f64 / f32::from(chart.rect.size.width) as f64;
                chart.tick(
                    count as f64 - offset,
                    format!("Release {count}"),
                    pal,
                    w,
                    cx,
                );
            }
            if let (Some(at), Some(text)) = (pointer, detail) {
                bubble(chart.rect, at, text, pal, w, cx);
            }
        },
    );
    col().gap_1().child(header).child(bars)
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
        let bars: Vec<_> = release_bars(&rows, 200, s.peak_late_ms * 1.10, 110.).collect();
        assert_eq!(bars.len(), 1);
        assert!((bars[0].height - 100.).abs() < 0.001);
        assert_eq!(bars[0].peak, 0);
        assert!(!bars[0].skipped);
    }

    #[test]
    fn skipped_release_marks_the_column_even_if_another_release_is_later() {
        let mut samples = [PaceSample::default(); 4];
        samples[0].skipped_slots = 2;
        samples[1].late_ms = 0.5;
        let bars: Vec<_> = release_bars(&samples, 2, 1., 120.).collect();
        assert_eq!(bars.len(), 2);
        assert!(bars[0].skipped);
        assert_eq!(bars[0].peak, 1);
        assert_eq!(bars[0].height, 60.);
        assert_eq!(bars[1].height, 0.7);
        assert!(!bars[1].skipped);
    }
}
