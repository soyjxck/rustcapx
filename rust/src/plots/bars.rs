//! Charts made of bars: how the samples of a recording spread, and how recordings compare.

use std::sync::Arc;

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align2, Color32, CornerRadius, FontId, Galley, Rect, Sense, Ui, WidgetInfo, WidgetType, pos2,
    vec2,
};

use super::canvas::{
    Canvas, Readout, hairline, label_font, offered_width, paint_tooltip, placeholder, reserve,
    widest,
};
use super::scale::{self, Axis};
use crate::palette::{Palette, colors};

/// The lower and the upper edge of a histogram bin and the number of samples in it.
type Bin = (f64, f64, usize);

/// Draws a histogram from bins of a lower edge, an upper edge and a number of samples.
///
/// The bars show the share of all samples. The axis below them carries bare numbers, because the
/// bins do not say what they measure. Bins should be equally wide: the height of a bar does not
/// make up for a wider bin.
pub fn distribution(ui: &mut Ui, bins: &[(f64, f64, usize)], color: Color32, height: f32) {
    let (id, chart) = reserve(ui, height);
    if !ui.is_rect_visible(chart) {
        return;
    }
    let ui = &*ui;
    let painter = ui.painter();
    let Some(spread) = Spread::of(bins) else {
        placeholder(ui, chart, "No samples");
        return;
    };

    let shares = (0.0, 1.08 * spread.share(spread.highest));
    let canvas = Canvas::new(painter, colors(ui), chart, shares, "%");
    let plot = canvas.plot;
    let across = Axis::new((spread.min, spread.max), plot.left(), plot.right());
    let bars = columns(bins, &spread, &across, &canvas.values);

    let response = ui.interact(plot, id, Sense::hover());
    // The whole height of the plot belongs to a bar, so that the lowest ones are easy to hit too.
    let pointed = response.hover_pos().and_then(|pointer| {
        let distance = |bar: &Rect| (bar.center().x - pointer.x).abs();
        let (index, bar) = bars
            .iter()
            .min_by(|a, b| distance(&a.1).total_cmp(&distance(&b.1)))?;
        (distance(bar) <= 0.5 * bar.width() + 2.0).then_some((pointer, *index))
    });
    response.widget_info(|| {
        let samples = scale::number(spread.total as f64, 0);
        let (min, max) = (
            scale::reading(spread.min, ""),
            scale::reading(spread.max, ""),
        );
        let summary = format!("Distribution of {samples} samples from {min} to {max}");
        WidgetInfo::labeled(WidgetType::Image, ui.is_enabled(), summary)
    });

    canvas.paint_grid(painter);
    for (index, bar) in &bars {
        // The bar under the pointer keeps its color while the others step back.
        let strength = match pointed {
            None => 0.85,
            Some((_, at)) if at == *index => 1.0,
            Some(_) => 0.45,
        };
        let radius = (0.3 * bar.width()).min(3.0) as u8;
        let corners = CornerRadius {
            nw: radius,
            ne: radius,
            sw: 0,
            se: 0,
        };
        painter.rect_filled(*bar, corners, color.gamma_multiply(strength));
    }

    let step = scale::nice_step(across.max - across.min, canvas.columns());
    let decimals = scale::decimals(step);
    let labels = scale::ticks((across.min, across.max), step)
        .into_iter()
        .map(|tick| (across.position(tick), scale::number(tick, decimals)));
    canvas.paint_footer(painter, labels, None);

    if let Some((pointer, index)) = pointed {
        let (low, high, count) = bins[index];
        let samples = scale::number(count as f64, 0);
        let noun = if count == 1 { "sample" } else { "samples" };
        let share = match spread.share(count) {
            share if share < 0.01 => "< 0.01%".to_owned(),
            share if share < 10.0 => scale::quantity(share, 2, "%"),
            share => scale::quantity(share, 1, "%"),
        };
        let readouts = vec![
            Readout::value(format!("{samples} {noun}")),
            Readout::detail(format!("{share}  ·  {}", edges(low, high))),
        ];
        paint_tooltip(ui, id, pointer, readouts);
    }
}

/// The edges of a bin, with no more decimals than it takes to tell them apart.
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

/// The bar of every bin that holds samples, with the index of the bin.
fn columns(bins: &[Bin], spread: &Spread, across: &Axis, up: &Axis) -> Vec<(usize, Rect)> {
    // Samples that are all equal can end up in a single bin without a width.
    let narrowest = if spread.min < spread.max {
        1.0
    } else {
        let room = across.position(across.max) - across.position(across.min);
        (0.5 * room).clamp(1.0, 24.0)
    };
    let base = up.position(0.0);
    bins.iter()
        .enumerate()
        .filter(|(_, bin)| is_bin(bin) && bin.2 > 0)
        .map(|(index, &(low, high, count))| {
            let (left, right) = (across.position(low), across.position(high));
            let gap = (0.15 * (right - left)).min(2.0);
            let half = 0.5 * (right - left - gap).max(narrowest);
            let center = 0.5 * (left + right);
            // A bin with one sample of many thousands still shows: it may be the stutter.
            let top = up.position(spread.share(count)).min(base - 2.0);
            let bar = Rect::from_min_max(pos2(center - half, top), pos2(center + half, base));
            (index, bar)
        })
        .collect()
}

/// The least height of the bar for the average, which leads a row.
const AVERAGE_BAR: f32 = 12.0;
/// The least height of the P1 bar below it.
const P1_BAR: f32 = 8.0;
/// The least space between the two.
const BAR_GAP: f32 = 4.0;
/// All of them together.
const BARS: f32 = AVERAGE_BAR + BAR_GAP + P1_BAR;
/// The least space between two rows.
const ROW_GAP: f32 = 12.0;
/// The space between a bar and its number.
const VALUE_GAP: f32 = 7.0;

/// Compares recordings by their frame rate: per row a name, the average FPS and the P1 FPS.
///
/// Rows keep the order they come in and share the height evenly. Every bar carries its number, so
/// there is no axis. `height` is a lower limit: the chart grows when its rows need more, rather
/// than leave some of them out.
pub fn comparison(ui: &mut Ui, rows: &[(&str, f64, f64)], height: f32) {
    let line = ui.fonts_mut(|fonts| fonts.row_height(&label_font()));
    // Names stand beside the bars, or above them where the bars need the width.
    let is_wide = offered_width(ui) >= 440.0;
    let name_height = if is_wide { 0.0 } else { line + 4.0 };
    let legend = line + 10.0;

    let needed = legend + (name_height + BARS + ROW_GAP) * rows.len() as f32;
    let (id, chart) = reserve(ui, height.max(needed));
    if !ui.is_rect_visible(chart) {
        return;
    }
    let ui = &*ui;
    let painter = ui.painter();
    if rows.is_empty() {
        placeholder(ui, chart, "Nothing to compare");
        return;
    }

    let palette = colors(ui);
    // The two series, which look the same in the legend, the rows and the tooltip.
    let &Palette {
        trace, alternate, ..
    } = palette;

    // The width goes to the names, the numbers behind the bars and, with what is left, the bars.
    let limit = if is_wide {
        0.32 * chart.width()
    } else {
        chart.width()
    };
    let names: Vec<Arc<Galley>> = rows
        .iter()
        .map(|&(name, ..)| {
            let mut job = LayoutJob::simple_singleline(name.to_owned(), name_font(), palette.text);
            job.wrap = TextWrapping::truncate_at_width(limit);
            painter.layout_job(job)
        })
        .collect();
    let left = if is_wide {
        chart.left() + widest(&names) + 12.0
    } else {
        chart.left()
    };
    let numbers = |unit: &str| -> Vec<[Arc<Galley>; 2]> {
        rows.iter()
            .map(|&(_, average, p1)| {
                [
                    painter.layout_no_wrap(rate(average, unit), name_font(), palette.text),
                    painter.layout_no_wrap(rate(p1, unit), label_font(), palette.muted),
                ]
            })
            .collect()
    };
    let room = |texts: &[[Arc<Galley>; 2]]| {
        chart.right() - left - VALUE_GAP - widest(texts.iter().flatten())
    };
    let mut values = numbers("FPS");
    if room(&values) < 0.4 * (chart.right() - left) {
        // The legend still names the unit.
        values = numbers("");
    }
    let longest = room(&values).max(1.0);
    let highest = rows
        .iter()
        .flat_map(|&(_, average, p1)| [average, p1])
        .filter(|value| value.is_finite())
        .fold(0.0, f64::max);

    let top = chart.top() + legend;
    let pitch = (chart.bottom() - top) / rows.len() as f32;
    // Rows with room to spare get heavier bars, up to a point.
    let weight = ((pitch - name_height - ROW_GAP) / BARS).clamp(1.0, 1.4);
    let block = name_height + weight * BARS;
    let response = ui.interact(chart, id, Sense::hover());
    let pointed = response.hover_pos().and_then(|pointer| {
        let row = ((pointer.y - top) / pitch).floor();
        (0.0..rows.len() as f32)
            .contains(&row)
            .then_some((pointer, row as usize))
    });
    response.widget_info(|| {
        let rows: Vec<String> = rows
            .iter()
            .map(|&(name, average, p1)| {
                let [average, p1] = [rate(average, AVERAGE), rate(p1, P1)];
                format!("{name}: {average}, {p1}")
            })
            .collect();
        WidgetInfo::labeled(WidgetType::Image, ui.is_enabled(), rows.join("; "))
    });

    let mut x = left;
    for (name, color) in [("Average FPS", trace), ("P1 FPS", alternate)] {
        let key = Rect::from_min_size(pos2(x, chart.top() + 0.5 * (line - 8.0)), vec2(8.0, 8.0));
        painter.rect_filled(key, 2.0, color);
        let place = pos2(key.right() + 6.0, chart.top());
        let text = painter.text(place, Align2::LEFT_TOP, name, label_font(), palette.muted);
        x = text.right() + 16.0;
    }

    for (index, (&(_, average, p1), (name, [average_text, p1_text]))) in
        rows.iter().zip(names.into_iter().zip(values)).enumerate()
    {
        let center = top + (index as f32 + 0.5) * pitch;
        let block_top = center - 0.5 * block;
        if pointed.is_some_and(|(_, at)| at == index) {
            let half = 0.5 * (block + ROW_GAP);
            let row = Rect::from_x_y_ranges(chart.x_range(), center - half..=center + half);
            painter.rect_filled(row, 4.0, palette.text.gamma_multiply(0.04));
        }

        let name_top = if is_wide {
            center - 0.5 * name.size().y
        } else {
            block_top
        };
        painter.galley(pos2(chart.left(), name_top), name, palette.text);

        let average_top = block_top + name_height;
        let p1_top = average_top + weight * (AVERAGE_BAR + BAR_GAP);
        for (value, text, top, thickness, color) in [
            (average, average_text, average_top, AVERAGE_BAR, trace),
            (p1, p1_text, p1_top, P1_BAR, alternate),
        ] {
            let length = bar_length(value, highest, longest);
            let bar = Rect::from_min_size(pos2(left, top), vec2(length, weight * thickness));
            let corners = CornerRadius {
                nw: 0,
                ne: 3,
                sw: 0,
                se: 3,
            };
            painter.rect_filled(bar, corners, color);
            let text_top = bar.center().y - 0.5 * text.size().y;
            painter.galley(pos2(bar.right() + VALUE_GAP, text_top), text, palette.text);
        }
    }
    painter.vline(left, top..=chart.bottom(), hairline(painter, palette.axis));

    if let Some((pointer, index)) = pointed {
        let (name, average, p1) = rows[index];
        let readouts = vec![
            Readout::detail(name.to_owned()),
            Readout::value(rate(average, AVERAGE)).keyed(trace),
            Readout::value(rate(p1, P1)).keyed(alternate),
        ];
        paint_tooltip(ui, id, pointer, readouts);
    }
}

/// The units of the two series where they stand without a legend.
const AVERAGE: &str = "average FPS";
const P1: &str = "P1 FPS";

fn name_font() -> FontId {
    FontId::proportional(13.0)
}

/// Whether a frame rate can be drawn.
fn is_rate(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

/// A frame rate, or a dash where there is none.
fn rate(value: f64, unit: &str) -> String {
    if is_rate(value) {
        scale::quantity(value, 1, unit)
    } else {
        "–".to_owned()
    }
}

/// The length of a bar, with `longest` for the `highest` value. Any rate above zero stays visible.
fn bar_length(value: f64, highest: f64, longest: f32) -> f32 {
    if is_rate(value) && value > 0.0 && highest > 0.0 {
        ((value / highest) as f32 * longest).max(1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use egui::{Shape, Theme};

    use super::*;
    use crate::plots::headless::{Stage, moved, texts};

    /// The bars of a series. Its key in the legend has the same color, but round corners.
    fn bars(shapes: &[Shape], color: Color32) -> Vec<Rect> {
        shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Rect(bar) if bar.fill == color && bar.corner_radius.nw == 0 => {
                    Some(bar.rect)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn bars_stand_side_by_side_and_a_rare_bin_still_shows() {
        let bins = [
            (0.0, 1.0, 999_990),
            (1.0, 2.0, 0),
            (2.0, 3.0, 9),
            (3.0, 4.0, 1),
        ];
        let spread = Spread::of(&bins).expect("samples");
        assert_eq!((spread.total, spread.highest), (1_000_000, 999_990));

        let across = Axis::new((spread.min, spread.max), 0.0, 400.0);
        let up = Axis::new((0.0, 100.0), 200.0, 0.0);
        let bars = columns(&bins, &spread, &across, &up);
        let indices: Vec<usize> = bars.iter().map(|bar| bar.0).collect();
        assert_eq!(indices, [0, 2, 3]);
        assert!(bars.iter().all(|(_, bar)| bar.height() >= 2.0));
        assert!(bars.iter().all(|(_, bar)| bar.bottom() == 200.0));
        assert!(
            bars.windows(2)
                .all(|pair| pair[0].1.right() < pair[1].1.left())
        );
        assert!(bars[0].1.height() > 199.0);
    }

    #[test]
    fn equal_samples_fill_a_visible_bar() {
        let bins = [(16.67, 16.67, 500)];
        let spread = Spread::of(&bins).expect("samples");
        let across = Axis::new((spread.min, spread.max), 0.0, 400.0);
        let up = Axis::new((0.0, 100.0), 200.0, 0.0);
        let bar = columns(&bins, &spread, &across, &up)[0].1;
        assert_eq!(bar.width(), 24.0);
        assert!((bar.center().x - 200.0).abs() < 0.01);
    }

    #[test]
    fn edges_have_the_decimals_that_tell_them_apart() {
        assert_eq!(edges(8.5, 9.0), "8.5 – 9.0");
        assert_eq!(edges(100.0, 110.0), "100 – 110");
        assert_eq!(edges(5.0, 5.0 + 35.0 / 32.0), "5.00 – 6.09");
        assert_eq!(edges(16.67, 16.67), "16.67");
    }

    #[test]
    fn a_histogram_reads_out_the_bin_under_the_pointer() {
        let bins = [(8.0, 8.5, 750), (8.5, 9.0, 250)];
        let mut stage = Stage::new(600.0, 200.0);
        let mut shown = |events| {
            stage.show(events, |ui| {
                distribution(ui, &bins, Color32::WHITE, 200.0);
            })
        };
        assert!(!texts(&shown(vec![])).contains(&"250 samples".to_owned()));
        // The second bin has the right half of the plot; the pointer is far above its bar.
        let texts = texts(&shown(vec![moved(500.0, 20.0)]));
        assert!(texts.contains(&"250 samples".to_owned()), "{texts:?}");
        assert!(
            texts.contains(&"25.0%  ·  8.5 – 9.0".to_owned()),
            "{texts:?}"
        );
    }

    #[test]
    fn bars_of_a_comparison_are_as_long_as_their_values() {
        let rows = [("Fast", 200.0, 150.0), ("Slow", 100.0, 50.0)];
        let mut stage = Stage::new(700.0, 200.0);
        let shapes = stage.show(vec![], |ui| comparison(ui, &rows, 200.0));

        let average = bars(&shapes, stage.palette().trace);
        let p1 = bars(&shapes, stage.palette().alternate);
        assert_eq!((average.len(), p1.len()), (2, 2));
        for (bar, share) in [(average[1], 0.5), (p1[0], 0.75), (p1[1], 0.25)] {
            assert!((bar.width() / average[0].width() - share).abs() < 0.001);
            assert_eq!(bar.left(), average[0].left());
        }
        assert!(average[0].width() > 300.0 && average[0].right() < 700.0);
        assert!(p1[0].top() > average[0].bottom());

        let texts = texts(&shapes);
        for expected in [
            "Fast",
            "Slow",
            "Average FPS",
            "P1 FPS",
            "200.0 FPS",
            "50.0 FPS",
        ] {
            assert!(
                texts.contains(&expected.to_owned()),
                "{expected}: {texts:?}"
            );
        }
    }

    #[test]
    fn rows_share_the_height_evenly() {
        let rows = [("Recording", 100.0, 80.0); 3];
        let mut stage = Stage::new(700.0, 232.0);
        let shapes = stage.show(vec![], |ui| comparison(ui, &rows, 232.0));
        let average = bars(&shapes, stage.palette().trace);
        let p1 = bars(&shapes, stage.palette().alternate);
        // Half of the space between two rows belongs to each, so the last one ends with half.
        let between = average[2].top() - p1[1].bottom();
        let below = 232.0 - p1[2].bottom();
        assert!((between - 2.0 * below).abs() < 0.1, "{between} and {below}");
        assert!(between > ROW_GAP && average[0].height() > AVERAGE_BAR);
    }

    #[test]
    fn a_comparison_grows_instead_of_leaving_rows_out() {
        let rows = [("Recording", 100.0, 80.0); 40];
        for width in [300.0, 700.0] {
            let mut stage = Stage::new(width, 200.0);
            let mut height = 0.0;
            let shapes = stage.show(vec![], |ui| {
                comparison(ui, &rows, 200.0);
                height = ui.min_rect().height();
            });
            let p1 = bars(&shapes, stage.palette().alternate);
            assert_eq!(p1.len(), 40);
            assert!(p1.iter().all(|bar| bar.bottom() < height));
        }
    }

    #[test]
    fn a_long_name_leaves_room_for_the_bars_and_is_read_out_in_full() {
        let name =
            "A recording with a name that is far too long to stand beside its bars".repeat(3);
        let rows = [(name.as_str(), 100.0, 80.0)];
        let mut stage = Stage::new(600.0, 100.0);
        stage.show(vec![], |ui| comparison(ui, &rows, 100.0));
        let events = vec![moved(300.0, 50.0)];
        let shapes = stage.show(events, |ui| comparison(ui, &rows, 100.0));

        let average = bars(&shapes, stage.palette().trace);
        assert!(average[0].width() > 200.0, "{:?}", average[0]);
        let is_cut_off: Vec<bool> = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Text(text) if text.galley.text() == name => Some(text.galley.elided),
                _ => None,
            })
            .collect();
        assert_eq!(is_cut_off, [true, false], "beside the bars, in the tooltip");
        assert!(texts(&shapes).contains(&"80.0 P1 FPS".to_owned()));
    }

    #[test]
    fn any_input_paints_at_any_size() {
        let histograms: [Vec<Bin>; 5] = [
            vec![],
            vec![(0.0, 1.0, 0)],
            vec![(f64::NAN, 1.0, 5), (2.0, 1.0, 5), (0.0, f64::INFINITY, 5)],
            vec![(8.0, 8.0, 3)],
            (0..400)
                .map(|bin| (f64::from(bin), f64::from(bin + 1), 1))
                .collect(),
        ];
        let comparisons: [&[(&str, f64, f64)]; 4] = [
            &[],
            &[("", 0.0, 0.0)],
            &[
                ("None", f64::NAN, f64::INFINITY),
                ("Below zero", -5.0, 60.0),
            ],
            &[("Two\nlines", 1e9, 1e-9)],
        ];

        let mut stage = Stage::new(1.0, 1.0);
        for width in [1.0, 5.0, 40.0, 130.0, 900.0] {
            for height in [1.0, 14.0, 60.0, 220.0] {
                stage.resize(width, height);
                // The stage checks every vertex, here with and without a tooltip.
                for at in [None, Some(moved(0.6 * width, 0.4 * height))] {
                    let events: Vec<_> = at.into_iter().collect();
                    for bins in &histograms {
                        stage.show(events.clone(), |ui| {
                            distribution(ui, bins, Color32::WHITE, height);
                        });
                    }
                    for rows in comparisons {
                        stage.show(events.clone(), |ui| comparison(ui, rows, height));
                    }
                }
            }
        }
    }

    #[test]
    fn a_missing_rate_is_a_dash_without_a_bar() {
        let rows = [("None", f64::NAN, f64::INFINITY), ("Half", -5.0, 60.0)];
        let mut stage = Stage::new(700.0, 100.0);
        let shapes = stage.show(vec![], |ui| comparison(ui, &rows, 100.0));
        let dashes = texts(&shapes).iter().filter(|text| *text == "–").count();
        assert_eq!(dashes, 3);
        let is_empty = |bar: &Rect| bar.width() == 0.0;
        assert!(bars(&shapes, stage.palette().trace).iter().all(is_empty));
        let p1 = bars(&shapes, stage.palette().alternate);
        assert!(is_empty(&p1[0]) && !is_empty(&p1[1]));
    }

    #[test]
    fn a_comparison_has_the_colors_of_its_page_and_a_histogram_keeps_its_own() {
        let color = Color32::from_rgb(20, 120, 200);
        let mut stage = Stage::new(700.0, 400.0);
        for theme in [Theme::Dark, Theme::Light] {
            stage.set_theme(theme);
            let palette = stage.palette();
            let shapes = stage.show(vec![], |ui| {
                comparison(ui, &[("Run", 120.0, 90.0)], 200.0);
                distribution(ui, &[(8.0, 8.5, 3), (8.5, 9.0, 1)], color, 200.0);
            });
            assert_eq!(bars(&shapes, palette.trace).len(), 1, "{theme:?}");
            assert_eq!(bars(&shapes, palette.alternate).len(), 1, "{theme:?}");
            let own = color.gamma_multiply(0.85);
            let is_own = |shape: &&Shape| matches!(shape, Shape::Rect(bar) if bar.fill == own);
            assert_eq!(shapes.iter().filter(is_own).count(), 2, "{theme:?}");
        }
    }
}
