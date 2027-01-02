//! Compare the recorded channels of one selection, independent of the chart's timing source.
use super::*;
use crate::{
    diagnostics::{Cadence, Diagnostics},
    model::Run,
};

#[cfg(test)]
mod tests;

fn percent(count: usize, rows: usize) -> String {
    if rows == 0 {
        return "—".into();
    }
    let pct = 100. * count as f64 / rows as f64;
    if count == 0 || count == rows {
        format!("{pct:.0}%")
    } else if pct < 0.05 {
        "<0.1%".into()
    } else if pct >= 99.95 {
        ">99.9%".into()
    } else if (39.95..40.).contains(&pct) {
        "<40%".into()
    } else {
        format!("{pct:.1}%")
    }
}

fn cadence(data: &Cadence, lang: Language) -> String {
    match (data.mean_ms, data.step_ms) {
        (Some(mean), Some(step)) => lang.message(
            "{} ms mean  ·  Mean frame-to-frame change {} ms",
            [format!("{mean:.2}"), format!("{step:.2}")],
        ),
        (Some(mean), None) => {
            lang.message("{} ms mean  ·  No adjacent pair", [format!("{mean:.2}")])
        }
        (None, _) => lang.text("No usable intervals").into(),
    }
}

/// The full description stays available on hover and through accessibility.
fn compact_cadence(data: &Cadence, lang: Language) -> Option<String> {
    let (mean, step) = (data.mean_ms?, data.step_ms?);
    Some(lang.message(
        "{} ms mean  ·  {} ms change",
        [format!("{mean:.2}"), format!("{step:.2}")],
    ))
}

fn latency(d: &Diagnostics, lang: Language) -> String {
    let samples = d.coverage.latency;
    // Same minimum fraction as the HUD, applied to this selection instead of the last second.
    if samples == 0 {
        lang.text("No instrumented samples").into()
    } else if 5 * samples < 2 * d.rows {
        lang.text("Insufficient coverage (below 40%)").into()
    } else if let Some(mean) = d.latency_ms {
        lang.message("{} ms mean  ·  Sampled rows only", [format!("{mean:.2}")])
    } else {
        lang.text("Mean unavailable").into()
    }
}

fn frame_labels(d: &Diagnostics, lang: Language) -> String {
    if d.unknown == d.rows {
        return lang.message(
            "{} unclassified  ·  None labelled as generated",
            [d.rows.to_string()],
        );
    }
    let generated = if d.generated == 0 {
        lang.text("None labelled as generated").into()
    } else {
        lang.message(
            "{} generated ({} of rows)",
            [d.generated.to_string(), percent(d.generated, d.rows)],
        )
    };
    lang.message(
        "{}  ·  {} application  ·  {} repeated  ·  {} unclassified",
        [
            generated,
            d.application.to_string(),
            d.repeated.to_string(),
            d.unknown.to_string(),
        ],
    )
}

fn drops(d: &Diagnostics, lang: Language) -> String {
    match d.coverage.dropped {
        0 => lang.text("Drop status unavailable").into(),
        known if known == d.rows => lang.message(
            "{} of {} marked dropped",
            [d.dropped.to_string(), known.to_string()],
        ),
        known => lang.message(
            "{} of {} marked dropped  ·  {} without status",
            [
                d.dropped.to_string(),
                known.to_string(),
                (d.rows - known).to_string(),
            ],
        ),
    }
}

struct Channel {
    name: &'static str,
    count: usize,
    coverage: String,
    reading: String,
    compact: Option<String>,
    hint: &'static str,
}
fn channels(d: &Diagnostics, run: &Run, lang: Language) -> [Channel; 3] {
    // SilkHz exports use the present channel for releases of the pacing wait, as in Sync.
    let paced = run
        .sensors
        .iter()
        .any(|s| s.key == "wait_ms" && s.name == "Pacing Wait");
    let channels = [
        (
            if paced {
                "Pacer intervals"
            } else {
                "Present intervals"
            },
            d.coverage.present,
            cadence(&d.present, lang),
            compact_cadence(&d.present, lang),
            "Change is the mean absolute difference between adjacent intervals. \
                 Gaps break the sequence.",
        ),
        (
            "Display intervals",
            d.coverage.display,
            cadence(&d.display, lang),
            compact_cadence(&d.display, lang),
            "Change is the mean absolute difference between successive display intervals. \
                 A missing interval alone cannot establish a drop.",
        ),
        (
            "PC latency",
            d.coverage.latency,
            latency(d, lang),
            None,
            "PC latency uses game markers and excludes mouse and monitor delay. \
                 The mean requires positive, finite samples on at least 40% of these rows. \
                 Open Sync & latency to inspect individual readings.",
        ),
    ];

    channels.map(|(name, count, reading, compact, hint)| Channel {
        name,
        count,
        coverage: lang.message(
            "{}/{} rows  ·  {}",
            [
                count.to_string(),
                d.rows.to_string(),
                percent(count, d.rows),
            ],
        ),
        reading,
        compact,
        hint,
    })
}
pub(super) fn show(a: &Analysis, run: &Run, lang: Language, p: Palette) -> Div {
    let d = &a.diagnostics;
    if d.rows == 0 {
        return div();
    }
    // Daylight uses a brighter blue for the bars than for text on glass.
    let bar = if p.dark {
        p.blue
    } else {
        gpui::hsla(p.blue.h, 0.95, 0.64, 1.)
    };
    let mut grid = wrap().gap(px(26.)).items_start();
    for (i, c) in channels(d, run, lang).into_iter().enumerate() {
        let fraction = c.count as f32 / d.rows as f32;
        let reading = match c.compact {
            Some(short) => label(short, 14., p.text).help(c.reading).into_any_element(),
            None => label(c.reading, 14., p.text).into_any_element(),
        };
        grid = grid.child(
            col()
                .gap(px(5.))
                .min_w(px(220.))
                .flex_1()
                .child(
                    label(lang.text(c.name), 15., p.text)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .id(("coverage-note", i))
                        .tooltip(crate::desktop::library::library_tip(lang.text(c.hint), p)),
                )
                .child(label(c.coverage, 13., p.muted))
                .child(
                    div().w_full().h(px(5.)).rounded_full().bg(p.border).child(
                        div()
                            .rounded_full()
                            .h_full()
                            .w(gpui::relative(fraction))
                            .bg(bar),
                    ),
                )
                .child(reading),
        );
    }
    card(p)
        .px(px(18.))
        .py(px(12.))
        .gap(px(8.))
        .child(
            wrap()
                .child(
                    label(lang.text("Frame delivery"), 20., p.text)
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                )
                .child(note(
                    if a.key.range.is_some() {
                        lang.text("Selection")
                    } else {
                        lang.text("Full run")
                    },
                    p,
                ))
                .child(note(&run.runtime, p)),
        )
        .child(grid.mb(px(5.)))
        .child(
            wrap()
                .justify_between()
                .child(label(lang.text("Frame labels"), 13., p.muted))
                .child(label(frame_labels(d, lang), 13., p.text)),
        )
        .child(label(drops(d, lang), 13., p.muted))
        .child(label(
            lang.text("FPS alone cannot confirm frame generation or measure input latency."),
            13.,
            p.muted,
        ))
}
