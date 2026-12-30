//! The frame time graph: the latest frames side by side, the newest at the right edge.

use super::is_frame;
use super::layout::{GraphStyle, Layout};
use eframe::egui::{Color32, Id, Mesh, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

/// Tops of the automatic scale, in ms.
const TOPS: [f32; 20] = [
    2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 15.0, 20.0, 25.0, 30.0, 40.0, 50.0, 70.0, 100.0,
    150.0, 200.0, 400.0, 1000.0,
];
/// Least width of a bar with the gap beside it, in units.
const BAR: f32 = 3.0;

/// Paints the graph and returns the top of its scale in ms, or `None` if there are no frames.
///
/// An automatic scale is kept under `id`, so that it does not change with every frame.
pub(super) fn paint(
    painter: &Painter,
    id: Id,
    rect: Rect,
    unit: f32,
    color: Color32,
    layout: &Layout,
    intervals_ms: &[f64],
) -> Option<f32> {
    let settings = layout.graph;
    let pixel = 1.0 / painter.pixels_per_point();
    let quiet = layout.labels.fade(layout.text_opacity);
    let floor = Stroke::new(pixel, quiet.gamma_multiply(0.4));
    painter.hline(rect.x_range(), rect.bottom(), floor);

    let frames = latest(intervals_ms, settings.frames);
    if frames.is_empty() {
        return None;
    }
    let target = settings.target_fps.map(|fps| 1000.0 / fps);
    let top = settings.ceiling_ms.unwrap_or_else(|| {
        painter.ctx().data_mut(|data| {
            let top = data.get_temp_mut_or(id, 0.0_f32);
            *top = automatic_top(&frames, target, *top);
            *top
        })
    });
    let y = |ms: f32| rect.bottom() - (ms / top).min(1.0) * rect.height();

    // Room for a line that runs along the top.
    let plot = painter.with_clip_rect(rect.expand2(vec2(0.0, unit)));
    if settings.style == GraphStyle::Bars {
        let per_bar = (settings.frames as f32 * BAR * unit / rect.width().max(1.0)).ceil();
        let width = rect.width() * per_bar / settings.frames as f32;
        for (age, group) in frames.rchunks(per_bar.max(1.0) as usize).enumerate() {
            let longest = group.iter().copied().fold(0.0, f32::max);
            let right = rect.right() - age as f32 * width;
            let bar = Rect::from_min_max(
                pos2(right - width + pixel, y(longest)),
                pos2(right, rect.bottom()),
            );
            plot.rect_filled(bar, 0.0, color);
        }
    } else {
        let step = rect.width() / (settings.frames - 1) as f32;
        let line: Vec<Pos2> = frames
            .iter()
            .rev()
            .enumerate()
            .map(|(age, ms)| pos2(rect.right() - age as f32 * step, y(*ms)))
            .collect();
        let width = (1.4 * unit).max(pixel);
        let shade = layout.shade();
        if shade != Color32::TRANSPARENT {
            plot.line(line.clone(), Stroke::new(width + 2.0 * pixel, shade));
        }
        if settings.style == GraphStyle::Area {
            plot.add(area(&line, rect.bottom(), color));
        }
        plot.line(line, Stroke::new(width, color));
    }

    if let Some(ms) = target {
        let y = y(ms);
        plot.extend(Shape::dashed_line(
            &[pos2(rect.left(), y), pos2(rect.right(), y)],
            Stroke::new(pixel, quiet),
            4.0 * unit,
            3.0 * unit,
        ));
    }
    Some(top)
}

/// The last `count` frames, oldest first.
fn latest(intervals_ms: &[f64], count: usize) -> Vec<f32> {
    let mut frames: Vec<f32> = intervals_ms
        .iter()
        .rev()
        .copied()
        .filter(|ms| is_frame(*ms))
        .take(count)
        .map(|ms| ms as f32)
        .collect();
    frames.reverse();
    frames
}

/// A round top for the scale. A steady frame time runs through its middle. A spike gets room up to
/// four times the median and is cut off beyond, or it would flatten all the other frames.
fn automatic_top(frames: &[f32], target_ms: Option<f32>, current: f32) -> f32 {
    let mut sorted = frames.to_vec();
    sorted.sort_unstable_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2];
    let longest = sorted[sorted.len() - 1];
    let wanted = (1.15 * longest)
        .clamp(2.0 * median, 4.0 * median)
        .max(target_ms.map_or(0.0, |ms| 1.1 * ms));
    // It only comes down once there is plenty of room, or it would flicker between two steps.
    if (0.6 * current..=current).contains(&wanted) {
        return current;
    }
    TOPS.into_iter()
        .find(|top| *top >= wanted)
        .unwrap_or(wanted)
}

/// Fills the space below the line, fading towards the bottom.
fn area(line: &[Pos2], bottom: f32, color: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    for (index, point) in (0_u32..).zip(line) {
        mesh.colored_vertex(*point, color.gamma_multiply(0.3));
        mesh.colored_vertex(pos2(point.x, bottom), color.gamma_multiply(0.03));
        if index > 0 {
            let first = 2 * index;
            mesh.add_triangle(first - 2, first - 1, first);
            mesh.add_triangle(first - 1, first, first + 1);
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_latest_real_frames_count() {
        let intervals = [9.0, f64::NAN, 1.0, 0.0, 2.0, -5.0, f64::INFINITY, 3.0];
        assert_eq!(latest(&intervals, 2), [2.0, 3.0]);
        assert_eq!(latest(&intervals, 50), [9.0, 1.0, 2.0, 3.0]);
        assert!(latest(&[f64::NAN], 50).is_empty());
    }

    #[test]
    fn a_steady_frame_time_runs_through_the_middle() {
        assert_eq!(automatic_top(&[7.0; 100], None, 0.0), 15.0);
        assert_eq!(automatic_top(&[16.7; 100], None, 0.0), 40.0);
    }

    #[test]
    fn a_spike_gets_room_but_does_not_flatten_the_rest() {
        let mut frames = [10.0_f32; 100];
        frames[50] = 30.0;
        assert_eq!(automatic_top(&frames, None, 0.0), 40.0);
        frames[50] = 900.0;
        assert_eq!(automatic_top(&frames, None, 0.0), 40.0);
    }

    #[test]
    fn the_scale_does_not_flicker_between_two_steps() {
        let mut top = automatic_top(&[7.4; 100], None, 0.0);
        assert_eq!(top, 15.0);
        for ms in [7.6, 7.4, 7.6, 7.4] {
            top = automatic_top(&[ms; 100], None, top);
            assert_eq!(top, 20.0);
        }
        assert_eq!(automatic_top(&[4.0; 100], None, top), 8.0);
    }

    #[test]
    fn the_target_is_always_on_the_scale() {
        let target = Some(1000.0 / 60.0);
        assert_eq!(automatic_top(&[4.0; 100], target, 0.0), 20.0);
    }

    #[test]
    fn the_area_is_a_strip_of_triangles_down_to_the_bottom() {
        let line = [pos2(0.0, 4.0), pos2(1.0, 2.0), pos2(2.0, 3.0)];
        let mesh = area(&line, 10.0, Color32::WHITE);
        assert!(mesh.is_valid());
        assert_eq!(mesh.triangles().count(), 4);
        let bounds = Rect::from_min_max(pos2(0.0, 2.0), pos2(2.0, 10.0));
        assert_eq!(mesh.calc_bounds(), bounds);
        assert!(area(&[], 10.0, Color32::WHITE).is_empty());
    }
}
