//! Narrow screens scroll sideways. Sensor rows are materialized only for the viewport.
use super::*;
use gpui::Hsla;

fn difference(pal: &Palette, avg: f64, baseline: Option<f64>) -> (String, Hsla) {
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
        if pct < 0. { pal.red } else { pal.green },
    )
}

fn cell(text: impl Into<String>, color: Hsla) -> Div {
    label(text, 12., color).w(px(76.)).flex_none().truncate()
}
fn headings(name: &str, columns: &[&str], p: Palette) -> Div {
    let mut head = row().child(note(name, p).flex_1());
    for (index, &col) in columns.iter().enumerate() {
        head = head.child(
            cell(col, p.muted)
                .id(("column-label", index))
                .tooltip(tip(col.to_owned())),
        );
    }
    head
}
pub(super) fn sensors(
    track_count: usize,
    selected: usize,
    lang: Language,
    cx: &mut Context<Desktop>,
) -> Div {
    let p = colors(cx);
    let list = list::list(
        "sensor-data",
        lang.text("Sensors"),
        track_count,
        (35., 9),
        cx,
        move |s, i, _, cx| {
            let t = s.selected().data.runs[s.current.run].sensors.get(i)?;
            let title = format!("{} · {}", t.name, t.kind);
            let mut item = row()
                .id(("track", i))
                .w_full()
                .h(px(35.))
                .cursor_pointer()
                .rounded(px(5.))
                .tooltip(crate::desktop::library::library_tip(
                    format!("{title}  ·  {}", t.key),
                    p,
                ))
                .when(i == selected, |r| r.bg(p.pressed))
                .hover(move |h| h.bg(p.hover))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.sensor_index = i;
                    cx.notify();
                }))
                .child(
                    label(
                        title.clone(),
                        13.,
                        if i == selected { p.blue } else { p.text },
                    )
                    .flex_1()
                    .truncate(),
                )
                .child(cell(&t.unit, p.muted));
            let stats = s.charts.sensor_data.summaries.get(i);
            if let Some(stats) = stats.and_then(Option::as_ref) {
                for value in [stats.mean, stats.min, stats.max, stats.p95] {
                    item = item.child(cell(format!("{value:.2}"), p.text));
                }
                item = item
                    .child(cell(format!("{} / {}", stats.valid, stats.missing), p.text))
                    .aria_label(lang.message(
                        "{}. Mean {}, minimum {}, maximum {}, P95 {} {}. Valid {}, missing {}.",
                        [
                            title,
                            format!("{:.2}", stats.mean),
                            format!("{:.2}", stats.min),
                            format!("{:.2}", stats.max),
                            format!("{:.2}", stats.p95),
                            t.unit.to_string(),
                            stats.valid.to_string(),
                            stats.missing.to_string(),
                        ],
                    ));
            } else {
                item = item
                    .child(cell(lang.text("No data"), p.muted))
                    .aria_label(format!("{title}. {}", lang.text("No data")));
                for _ in 0..4 {
                    item = item.child(cell("—", p.muted));
                }
            }
            Some(item)
        },
    )
    .at(selected)
    .tall()
    .follow(|s, i| s.sensor_index = i);
    div().child(
        div().id("sensor-wide").overflow_x_scroll().child(
            col()
                .min_w(px(694.))
                .max_w(px(1000.))
                .gap(px(3.))
                .child(
                    headings(
                        lang.text("Sensor"),
                        &[
                            lang.text("Unit"),
                            lang.text("Mean"),
                            "Min",
                            "Max",
                            "P95",
                            lang.text("Valid / gap"),
                        ],
                        p,
                    )
                    .pr(px(list::BAR)),
                )
                .child(list),
        ),
    )
}
pub(super) fn show(rows: &[(String, Option<Metrics>)], lang: Language, p: Palette) -> Div {
    let baseline = rows
        .first()
        .and_then(|(_, m)| m.as_ref())
        .map(|m| m.avg_fps);
    let mut table = col().min_w(px(610.)).max_w(px(1000.)).child(headings(
        lang.text("Run"),
        &[
            lang.text("Avg FPS"),
            lang.text("vs first"),
            lang.text("P1 FPS"),
            "P99 ms",
            lang.text("Stutter"),
        ],
        p,
    ));
    for (i, (name, m)) in rows.iter().enumerate() {
        let mut r = row().child(label(name, 13., p.text).flex_1().min_w(px(0.)));
        if let Some(m) = m {
            let (change, color) = if i == 0 {
                (lang.text("Baseline").into(), p.muted)
            } else {
                difference(&p, m.avg_fps, baseline)
            };
            r = r
                .child(cell(format!("{:.2}", m.avg_fps), p.text))
                .child(cell(change, color))
                .child(cell(format!("{:.2}", m.p1_fps), p.text))
                .child(cell(format!("{:.2}", m.p99_ms), p.text))
                .child(cell(format!("{:.2}%", m.stutter_pct), p.text));
        } else {
            r = r.child(cell(lang.text("No data"), p.muted));
            for _ in 0..4 {
                r = r.child(cell("—", p.muted));
            }
        }
        table = table.child(r);
    }
    card(p)
        .child(heading(lang.text("Run details"), p))
        .child(div().id("compare-table").overflow_x_scroll().child(table))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_gain_or_loss_when_the_reference_is_missing_or_the_display_rounds_to_zero() {
        let pal = &Palette::new(crate::desktop::Appearance::Dark);
        assert_eq!(difference(pal, 80., None), ("—".into(), pal.muted));
        assert_eq!(difference(pal, 80., Some(0.)), ("—".into(), pal.muted));
        assert_eq!(
            difference(pal, 99.99, Some(100.)),
            ("0.0%".into(), pal.muted)
        );
        assert_eq!(
            difference(pal, 108., Some(100.)),
            ("+8.0%".into(), pal.green)
        );
        assert_eq!(difference(pal, 93., Some(100.)), ("-7.0%".into(), pal.red));
    }
}
