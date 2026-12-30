//! Compare the recorded channels of one selection, independent of the chart's timing source.
use super::{Analysis, badge, colors, panel, section, small};
use crate::{
    diagnostics::{Cadence, Diagnostics},
    model::Run,
};
use egui::{RichText, Sense, Ui, vec2};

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

fn cadence(data: &Cadence) -> String {
    match (data.mean_ms, data.step_ms) {
        (Some(mean), Some(step)) => format!("{mean:.2} ms mean  ·  {step:.2} ms change"),
        (Some(mean), None) => format!("{mean:.2} ms mean  ·  No adjacent pair"),
        (None, _) => "No usable intervals".into(),
    }
}

fn latency(d: &Diagnostics) -> String {
    let samples = d.coverage.latency;
    // Same minimum fraction as the HUD, applied to this selection instead of the last second.
    if samples == 0 {
        "No instrumented samples".into()
    } else if 5 * samples < 2 * d.rows {
        "Insufficient coverage (below 40%)".into()
    } else if let Some(mean) = d.latency_ms {
        format!("{mean:.2} ms mean  ·  Sampled rows only")
    } else {
        "Mean unavailable".into()
    }
}

fn frame_labels(d: &Diagnostics) -> String {
    if d.unknown == d.rows {
        return format!("{} unclassified  ·  None labelled as generated", d.rows);
    }
    let generated = if d.generated == 0 {
        "None labelled as generated".into()
    } else {
        format!(
            "{} generated ({} of rows)",
            d.generated,
            percent(d.generated, d.rows)
        )
    };
    format!(
        "{generated}  ·  {} application  ·  {} repeated  ·  {} unclassified",
        d.application, d.repeated, d.unknown
    )
}

fn drops(d: &Diagnostics) -> String {
    match d.coverage.dropped {
        0 => "Drop status unavailable".into(),
        known if known == d.rows => format!("{} of {known} marked dropped", d.dropped),
        known => format!(
            "{} of {known} marked dropped  ·  {} without status",
            d.dropped,
            d.rows - known
        ),
    }
}

pub(super) fn show(ui: &mut Ui, a: &Analysis, run: &Run) {
    let d = &a.diagnostics;
    if d.rows == 0 {
        return;
    }
    let pal = colors(ui);
    panel(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.;
        ui.spacing_mut().interact_size.y = 20.;
        ui.horizontal_wrapped(|ui| {
            section(ui, "Frame delivery");
            badge(
                ui,
                if a.key.range.is_some() {
                    "Selection"
                } else {
                    "Full run"
                },
                pal.trace,
            );
            if !run.runtime.is_empty() {
                badge(ui, &run.runtime, pal.neutral);
            }
            small(
                ui,
                "FPS alone cannot confirm frame generation or measure input latency.",
            );
        });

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
                cadence(&d.present),
                "Change is the mean absolute difference between adjacent intervals. \
                 Gaps break the sequence.",
            ),
            (
                "Display intervals",
                d.coverage.display,
                cadence(&d.display),
                "Change is the mean absolute difference between successive display intervals. \
                 A missing interval alone cannot establish a drop.",
            ),
            (
                "PC latency",
                d.coverage.latency,
                latency(d),
                "PC latency uses game markers and excludes mouse and monitor delay. \
                 The mean requires positive, finite samples on at least 40% of these rows. \
                 Open Sync & latency to inspect individual readings.",
            ),
        ];
        let channel = |ui: &mut Ui, index: usize| {
            let (name, count, value, hint) = &channels[index];
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.;
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(*name).color(pal.text));
                    small(
                        ui,
                        format!("{count}/{} rows  ·  {}", d.rows, percent(*count, d.rows)),
                    );
                });
                let (mut bar, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 4.), Sense::hover());
                ui.painter().rect_filled(bar, 2., pal.border);
                if *count > 0 {
                    bar.set_width(bar.width() * (*count as f32 / d.rows as f32));
                    ui.painter().rect_filled(bar, 2., pal.trace);
                }
                small(ui, value);
            })
            .response
            .on_hover_text(*hint);
        };
        if ui.available_width() >= 750. {
            ui.columns(channels.len(), |cols| {
                for (i, col) in cols.iter_mut().enumerate() {
                    channel(col, i);
                }
            });
        } else {
            for i in 0..channels.len() {
                channel(ui, i);
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Frame labels");
            small(ui, frame_labels(d)).on_hover_text(
                "Only explicit frame types count as generated. \
                 Application labels can include generated frames.",
            );
            ui.separator();
            small(ui, drops(d))
                .on_hover_text("Only recorded drop flags count. Rows without a flag are excluded.");
        });
    });
}
