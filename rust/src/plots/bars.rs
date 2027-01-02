//! Frequency distributions and grouped rates share the timeline axes and typography.
use super::{
    Chart, Fitted, bubble,
    scale::{self, Axis},
};
use crate::desktop::ui::{Palette, col, colors, label, row};
use gpui::{Bounds, Div, HitboxBehavior, Hsla, canvas, div, fill, point, prelude::*, px, relative};

type Bin = (f64, f64, usize);

/// The room that the bar of the slower samples takes from the scale.
const SLOWER: f32 = 24.;

/// Samples beyond the last bin stand in a bar of their own, which is not on the scale.
pub fn distribution(bins: &[Bin], slower: usize, color: Hsla, height: f32) -> Div {
    let bins = bins.to_vec();
    div()
        .w_full()
        .flex_none()
        .on_mouse_move(|_, w, _| w.refresh())
        .child(Fitted::new(
            height,
            canvas(
                |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
                move |bounds, hit, w, cx| {
                    let Some(mut spread) = Spread::of(&bins) else {
                        return;
                    };
                    spread.total += slower;
                    spread.highest = spread.highest.max(slower);
                    let mut scaled = bounds;
                    if slower > 0 {
                        scaled.size.width -= px(SLOWER);
                    }
                    let Some(chart) = Chart::new(
                        scaled,
                        (spread.min, spread.max),
                        (0., spread.share(spread.highest) * 1.05),
                    ) else {
                        return;
                    };
                    let p = colors(cx);
                    chart.grid("%", p, w, cx);
                    chart.ticks(false, p, w, cx);
                    let at = w.mouse_position();
                    let mut hover = None;
                    let steps = bins.iter().filter(|bin| is_bin(bin)).map(|&(lo, hi, n)| {
                        let across = if lo == hi {
                            (chart.rect.left(), chart.rect.right())
                        } else {
                            (px(chart.x.position(lo)), px(chart.x.position(hi)))
                        };
                        (across, edges(lo, hi), n)
                    });
                    let beyond = (slower > 0).then(|| {
                        let left = chart.rect.right() + px(22.);
                        let across = (left, left + px(24.));
                        let place = Chart {
                            x: Axis::new((0., 1.), across.0.into(), across.1.into()),
                            ..chart
                        };
                        place.tick(0.5, "slower".into(), p, w, cx);
                        let from = scale::reading(spread.max, "");
                        (across, format!("≥ {from}"), slower)
                    });
                    for ((left, right), range, n) in steps.chain(beyond) {
                        let active = hit.is_hovered(w)
                            && at.y >= chart.rect.top()
                            && at.y < chart.rect.bottom()
                            && at.x >= left
                            && at.x < right;
                        if active {
                            hover = Some(format!("{range} ms  ·  {n}  ·  {:.2}%", spread.share(n)));
                        }
                        if n > 0 {
                            let top = px(chart.y.position(spread.share(n)))
                                .min(chart.rect.bottom() - px(1.));
                            let b = Bounds::from_corners(
                                point(left, top),
                                point((right - px(1.)).max(left + px(1.)), chart.rect.bottom()),
                            );
                            w.paint_quad(fill(b, if active { color } else { color.opacity(0.78) }));
                        }
                    }
                    if let Some(text) = hover {
                        bubble(chart.rect, at, text, p, w, cx);
                    }
                },
            )
            .size_full(),
        ))
}

pub(crate) fn comparison(rows: &[(&str, f64, f64)], p: Palette) -> Div {
    let highest = rows
        .iter()
        .flat_map(|&(_, a, b)| [a, b])
        .filter(|v| v.is_finite())
        .fold(0., f64::max);
    let mut view = col().gap(px(12.)).child(
        row()
            .gap(px(12.))
            .child(label("Average FPS", 12., p.accent))
            .child(label("P1 FPS", 12., p.blue)),
    );
    for &(name, avg, p1) in rows {
        let mut bars = col().gap(px(3.)).child(label(name, 13., p.text));
        for (value, color) in [(avg, p.accent), (p1, p.blue)] {
            let valid = value.is_finite() && value > 0.;
            let share = if valid && highest > 0. {
                (value / highest) as f32
            } else {
                0.
            };
            bars = bars.child(
                row()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .h(px(7.))
                            .rounded(px(3.))
                            .bg(p.tile)
                            .child(div().h_full().rounded(px(3.)).bg(color).w(relative(share))),
                    )
                    .child(
                        label(
                            if valid {
                                format!("{value:.1}")
                            } else {
                                "—".into()
                            },
                            12.,
                            p.text,
                        )
                        .w(px(62.)),
                    ),
            );
        }
        view = view.child(bars);
    }
    view
}

fn edges(low: f64, high: f64) -> String {
    let width = high - low;
    if width <= 0.0 {
        return scale::reading(low, "");
    }
    // Bins cut from the range of the samples rarely have round edges.
    let useful = (2.0 - width.log10().floor()).clamp(0.0, 4.0) as usize;
    let decimals = scale::decimals(width).min(useful);
    let [low, high] = [low, high].map(|edge| scale::number(edge, decimals));
    format!("{low} – {high}")
}

/// What the bins of a histogram say together.
struct Spread {
    min: f64,
    max: f64,
    total: usize,
    highest: usize,
}

impl Spread {
    fn of(bins: &[Bin]) -> Option<Self> {
        let mut spread = Self {
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
            total: 0,
            highest: 0,
        };
        for &(low, high, count) in bins.iter().filter(|bin| is_bin(bin)) {
            spread.min = spread.min.min(low);
            spread.max = spread.max.max(high);
            spread.total += count;
            spread.highest = spread.highest.max(count);
        }
        (spread.total > 0).then_some(spread)
    }

    /// The share of all samples, in percent.
    fn share(&self, count: usize) -> f64 {
        100.0 * count as f64 / self.total as f64
    }
}

fn is_bin(&(low, high, _): &Bin) -> bool {
    low.is_finite() && high.is_finite() && low <= high
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edges_have_the_decimals_that_tell_them_apart() {
        assert_eq!(edges(8.5, 9.0), "8.5 – 9.0");
        assert_eq!(edges(100.0, 110.0), "100 – 110");
        assert_eq!(edges(5.0, 5.0 + 35.0 / 32.0), "5.00 – 6.09");
        assert_eq!(edges(16.67, 16.67), "16.67");
    }

    #[test]
    fn rare_and_equal_samples_are_counted_without_invalid_bins() {
        let s = Spread::of(&[(10., 10., 2), (10., 15., 1), (15., 11., 999)]).unwrap();
        assert_eq!(s.highest, 2);
        assert_eq!(s.total, 3);
        assert_eq!(s.share(3), 100.);
        assert!(Spread::of(&[(1., 2., 0)]).is_none());
    }
}
