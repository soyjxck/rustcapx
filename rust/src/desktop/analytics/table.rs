//! A comparison keeps the same column positions even when a run lacks timing data.
use super::Metrics;
use crate::palette::{Palette, colors};
use egui::{Align, Color32, Label, Layout, Rect, RichText, Sense, Stroke, Ui, UiBuilder, vec2};

/// Leave room for a meaningful run name at laptop widths. Numeric columns share
/// the remaining space, with a little more room for the change from baseline.
fn columns(width: f32) -> [f32; 6] {
    let value = (width * 0.126).clamp(76., 154.);
    let change = (value + 12.).max(94.);
    [
        width - value * 4. - change,
        value,
        change,
        value,
        value,
        value,
    ]
}

fn difference(pal: &Palette, avg: f64, baseline: Option<f64>, first: bool) -> (String, Color32) {
    if first {
        return ("Baseline".into(), pal.muted);
    }
    let Some(base) = baseline.filter(|base| *base > 0.) else {
        return ("—".into(), pal.muted);
    };
    let pct = (avg / base - 1.) * 100.;
    if !pct.is_finite() {
        return ("—".into(), pal.muted);
    }
    if pct.abs() < 0.05 {
        return ("0.0%".into(), pal.muted);
    }
    (
        format!("{pct:+.1}%"),
        if pct < 0. { pal.red } else { pal.good },
    )
}

const SENSOR_HEIGHT: f32 = 37.;

#[derive(Clone, Copy)]
enum Row<'a> {
    Header,
    Comparison { baseline: bool },
    Sensor { selected: bool, key: &'a str },
}

/// Use real labels for copying and accessibility. Sensor rows also form one
/// keyboard-focusable button, including the space between the measurements.
fn row<const N: usize>(ui: &mut Ui, cells: [RichText; N], widths: [f32; N], kind: Row<'_>) -> bool {
    let pal = colors(ui);
    let header = matches!(kind, Row::Header);
    let (height, sense) = match kind {
        Row::Header => (30., Sense::hover()),
        Row::Comparison { .. } => (41., Sense::hover()),
        Row::Sensor { .. } => (SENSOR_HEIGHT, Sense::click()),
    };
    let (rect, response) = ui.allocate_exact_size(vec2(widths.iter().sum(), height), sense);
    if !ui.is_rect_visible(rect) {
        return false;
    }
    if let Row::Sensor { selected, key } = kind {
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Button,
                ui.is_enabled(),
                selected,
                format!("{} {} · {key}", cells[0].text(), cells[1].text()),
            )
        });
        response
            .clone()
            .on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let p = ui.painter();
    if matches!(kind, Row::Sensor { selected: true, .. }) {
        p.rect_filled(rect, 5., pal.trace.gamma_multiply(0.10));
        p.vline(
            rect.left() + 1.,
            rect.shrink(5.).y_range(),
            Stroke::new(2_f32, pal.trace),
        );
    } else if !header && response.contains_pointer() {
        p.rect_filled(rect, 5., pal.text.gamma_multiply(0.045));
    } else if matches!(kind, Row::Comparison { baseline: true }) {
        p.rect_filled(rect, 5., pal.muted.gamma_multiply(0.06));
    }
    p.hline(
        rect.x_range(),
        rect.bottom(),
        Stroke::new(1_f32, pal.border),
    );
    if response.has_focus() {
        p.rect_stroke(
            rect,
            5.,
            Stroke::new(1_f32, pal.trace),
            egui::StrokeKind::Inside,
        );
    }
    let mut left = rect.left();
    for (col, (text, w)) in cells.into_iter().zip(widths).enumerate() {
        let area = Rect::from_x_y_ranges((left + 7.)..=(left + w - 7.), rect.y_range());
        let layout = if col == 0 {
            Layout::left_to_right(Align::Center)
        } else {
            Layout::right_to_left(Align::Center)
        };
        let mut cell = ui.new_child(UiBuilder::new().max_rect(area).layout(layout));
        cell.shrink_clip_rect(area);
        let value = text.text().to_owned();
        let label = Label::new(text).truncate();
        let label = cell.add(if matches!(kind, Row::Sensor { .. }) {
            label.selectable(false).sense(Sense::hover())
        } else {
            label
        });
        if let (Row::Sensor { key, .. }, 0) = (kind, col) {
            label.on_hover_text(format!("{value}  ·  {key}"));
        } else if header && value == "vs first" {
            label.on_hover_text("Average FPS compared with the first run, using unrounded values.");
        } else if col == 0 || !header {
            label.on_hover_text(value);
        }
        left += w;
    }
    response.clicked()
}

fn sensor_widths(width: f32) -> [f32; 7] {
    let number = (width * 0.125).clamp(80., 150.);
    let count = number.max(110.) + 12.;
    let unit = (width * 0.08).clamp(60., 92.);
    [
        width - unit - number * 4. - count,
        unit,
        number,
        number,
        number,
        number,
        count,
    ]
}

pub(super) fn sensors(
    ui: &mut Ui,
    tracks: &[crate::model::SensorTrack],
    summaries: &[Option<crate::sensors::SensorSummary>],
    selected: &mut usize,
) {
    let pal = colors(ui);
    egui::ScrollArea::horizontal()
        .id_salt("sensor_columns")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let width = ui.available_width().max(660.);
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.;
            let widths = sensor_widths(width);
            row(
                ui,
                [
                    "Sensor",
                    "Unit",
                    "Mean",
                    "Min",
                    "Max",
                    "P95",
                    "Valid / missing",
                ]
                .map(|title| RichText::new(title).color(pal.muted).size(13.)),
                widths,
                Row::Header,
            );
            // Keep the column labels visible while scrolling through large
            // telemetry imports. Format just the rows in view.
            egui::ScrollArea::vertical()
                .id_salt("sensor_table")
                .max_height(405.)
                .auto_shrink([false, true])
                .show_rows(ui, SENSOR_HEIGHT, tracks.len(), |ui, visible| {
                    for i in visible {
                        let track = &tracks[i];
                        let active = i == *selected;
                        let name = RichText::new(&track.name).color(if active {
                            pal.trace
                        } else {
                            pal.text
                        });
                        let unit = RichText::new(&track.unit).color(pal.muted).size(13.);
                        let number = |value: String| {
                            RichText::new(value).monospace().size(13.5).color(pal.text)
                        };
                        let cells = if let Some(s) = summaries.get(i).and_then(Option::as_ref) {
                            [
                                name,
                                unit,
                                number(format!("{:.2}", s.mean)),
                                number(format!("{:.2}", s.min)),
                                number(format!("{:.2}", s.max)),
                                number(format!("{:.2}", s.p95)),
                                number(format!("{} / {}", s.valid, s.missing)),
                            ]
                        } else {
                            let dash = || RichText::new("—").color(pal.muted);
                            [
                                name,
                                unit,
                                RichText::new("No data").color(pal.muted).size(13.),
                                dash(),
                                dash(),
                                dash(),
                                dash(),
                            ]
                        };
                        let kind = Row::Sensor {
                            selected: active,
                            key: &track.key,
                        };
                        if row(ui, cells, widths, kind) {
                            *selected = i;
                        }
                    }
                });
        });
}

pub(super) fn show(ui: &mut Ui, rows: &[(String, Option<Metrics>)]) {
    let pal = colors(ui);
    let baseline = rows
        .first()
        .and_then(|(_, stats)| stats.as_ref())
        .map(|v| v.avg_fps);
    // Only very narrow windows need to scroll sideways. Never put a numeric
    // reading into its neighbour, even for unusually large input values.
    egui::ScrollArea::horizontal()
        .id_salt("compare_table")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(580.));
            ui.spacing_mut().item_spacing.y = 0.;
            row(
                ui,
                ["Run", "Avg FPS", "vs first", "P1 FPS", "P99 ms", "Stutter"]
                    .map(|title| RichText::new(title).color(pal.muted).size(13.)),
                columns(ui.available_width()),
                Row::Header,
            );
            for (i, (name, metrics)) in rows.iter().enumerate() {
                let title = RichText::new(name).color(pal.text).size(14.);
                let number =
                    |value: String| RichText::new(value).monospace().size(14.).color(pal.text);
                let cells = if let Some(m) = metrics {
                    let (change, color) = difference(pal, m.avg_fps, baseline, i == 0);
                    [
                        title,
                        number(format!("{:.2}", m.avg_fps)),
                        RichText::new(change).color(color).size(14.),
                        number(format!("{:.2}", m.p1_fps)),
                        number(format!("{:.2}", m.p99_ms)),
                        number(format!("{:.2}%", m.stutter_pct)),
                    ]
                } else {
                    let dash = || RichText::new("—").color(pal.muted);
                    [
                        title,
                        RichText::new("No data").color(pal.muted).size(13.),
                        dash(),
                        dash(),
                        dash(),
                        dash(),
                    ]
                };
                row(
                    ui,
                    cells,
                    columns(ui.available_width()),
                    Row::Comparison { baseline: i == 0 },
                );
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SensorTrack;
    use egui::{CentralPanel, Context, Event, Modifiers, PointerButton, Pos2, RawInput, Shape};

    #[test]
    fn sensor_readings_select_the_track_and_only_visible_rows_are_painted() {
        let ctx = Context::default();
        let tracks = (0..128)
            .map(|i| SensorTrack {
                key: format!("id-{i}"),
                name: format!("Processor {i}"),
                unit: format!("unit {i}"),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let mut selected = 0;
        let mut pass = |events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(720., 540.))),
                events,
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| sensors(ui, &tracks, &[], &mut selected));
            });
            let mut cell = None;
            for item in output.shapes {
                if let Shape::Text(t) = &item.shape {
                    assert_ne!(t.galley.text(), "Processor 127");
                    if t.galley.text() == "unit 3" {
                        cell = Some(item.shape.visual_bounding_rect().center());
                    }
                }
            }
            cell.expect("fourth row visible")
        };
        pass(vec![]);
        let pos = pass(vec![]);
        for pressed in [true, false] {
            pass(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        assert_eq!(selected, 3);
    }

    #[test]
    fn columns_fit_compact_and_maximised_windows() {
        for w in [580., 626., 1024., 2220., 3840.] {
            let cols = columns(w);
            assert!((cols.iter().sum::<f32>() - w).abs() < 0.01);
            assert!(cols[0] >= 170.);
            assert!(cols[2] >= 94.);
            assert!(cols.iter().all(|n| *n >= 76.));
            let w = w.max(660.);
            let sensors = sensor_widths(w);
            assert!((sensors.iter().sum::<f32>() - w).abs() < 0.01);
            assert!(sensors[0] >= 148. && sensors[6] >= 122.);
        }
    }

    #[test]
    fn no_gain_or_loss_when_the_reference_is_missing_or_the_display_rounds_to_zero() {
        let pal = &crate::palette::DARK;
        assert_eq!(difference(pal, 80., None, false), ("—".into(), pal.muted));
        assert_eq!(
            difference(pal, 80., Some(0.), false),
            ("—".into(), pal.muted)
        );
        assert_eq!(
            difference(pal, 99.99, Some(100.), false),
            ("0.0%".into(), pal.muted)
        );
        assert_eq!(
            difference(pal, 108., Some(100.), false),
            ("+8.0%".into(), pal.good)
        );
        assert_eq!(
            difference(pal, 93., Some(100.), false),
            ("-7.0%".into(), pal.red)
        );
    }
}
