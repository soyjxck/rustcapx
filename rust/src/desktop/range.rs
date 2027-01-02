//! Select the analyzed time range with numbers. The charts take it from the mouse alone.
use super::{Desktop, input::commit_field, ui::*};
use crate::model::Window;
use gpui::{Context, Div, prelude::*};

/// The fields show milliseconds, so the last frame can lie a little before what they say.
const ROUNDING_S: f64 = 0.0005;

impl Desktop {
    /// The time from the first to the last frame of the selected run.
    fn whole_run(&self) -> Option<Window> {
        let frames = &self.selected().data.runs[self.current.run].frames;
        let run = Window {
            start_s: frames.first()?.time_s,
            end_s: frames.last()?.time_s,
        };
        (run.end_s > run.start_s).then_some(run)
    }

    /// A switch that starts with the whole run, and two fields to narrow it down.
    pub(super) fn range_controls(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let mut controls = row().gap(px(6.)).child(button(
            "range-select",
            lang.text("Select range"),
            self.range.is_some(),
            self.whole_run().is_some(),
            cx,
            |app| {
                app.range = match app.range {
                    Some(_) => None,
                    None => app.whole_run(),
                }
            },
        ));
        let Some(range) = self.range else {
            return controls;
        };
        for (id, name, time, start) in [
            ("range-from", "From", range.start_s, true),
            ("range-to", "to", range.end_s, false),
        ] {
            controls = controls
                .child(label(lang.text(name), 13., p.muted))
                .child(commit_field(
                    id,
                    format!("{time:.3}"),
                    (lang.text(name), lang.text("Seconds")),
                    92.,
                    cx,
                    move |app, text| app.type_range(start, &text),
                ));
        }
        controls.child(label("s", 13., p.muted))
    }

    fn type_range(&mut self, start: bool, text: &str) {
        let Some(run) = self.whole_run() else { return };
        let mut range = self.range.unwrap_or(run);
        let typed = text.trim().replace(',', ".").parse::<f64>().ok();
        let inside =
            |time: &f64| (run.start_s - ROUNDING_S..=run.end_s + ROUNDING_S).contains(time);
        if let Some(time) = typed.filter(inside) {
            // A displayed endpoint can round into the run as well as out of it. Preserve
            // the boundary frame when the user commits that value, including for very short runs.
            let bound = if start { run.start_s } else { run.end_s };
            let time = if time == (bound * 1_000.).round_ties_even() / 1_000. {
                bound
            } else {
                time.clamp(run.start_s, run.end_s)
            };
            if start {
                range.start_s = time;
            } else {
                range.end_s = time;
            }
            if range.end_s > range.start_s {
                self.range = Some(range);
                return;
            }
        }
        let text = self.prefs.language.message(
            "Choose a start and a later end between {} and {} s.",
            [run.start_s, run.end_s].map(|time| format!("{time:.3}")),
        );
        self.inform(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_range_stays_inside_the_run_and_in_order() {
        let mut app = Desktop::default();
        let run = app.whole_run().unwrap();
        app.type_range(true, " 12,5 ");
        app.type_range(false, "20");
        let chosen = Window {
            start_s: 12.5,
            end_s: 20.,
        };
        assert_eq!(app.range, Some(chosen));
        for (start, text) in [
            (true, "20"),
            (true, "-1"),
            (false, "12.5"),
            (false, "9999"),
            (false, "later"),
        ] {
            app.notice = None;
            app.type_range(start, text);
            assert_eq!(app.range, Some(chosen), "{text}");
            assert!(app.notice.is_some(), "{text}");
        }
        // The end as the field shows it, rounded to the nearest millisecond.
        app.notice = None;
        app.type_range(false, &format!("{:.3}", run.end_s));
        assert_eq!(app.range.unwrap().end_s, run.end_s);
        assert!(app.notice.is_none());
    }
}
