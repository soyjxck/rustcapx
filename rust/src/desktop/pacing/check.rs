//! Check the rate observed in a recording independently of the timer simulator.
//! Use disjoint spans of complete intervals. Never bridge missing data, round a
//! fractional target to an integer, or imply that a particular limiter ran.
use super::{Desktop, caption};
use crate::desktop::{records, series, ui::*};
use crate::model::Session;
use gpui::{Context, Div, prelude::*};
use std::sync::{Arc, Weak};

#[derive(Default, Debug)]
struct Rate {
    valid: usize,
    missing: usize,
    early: usize,
    blocks: usize,
    above: usize,
    below: usize,
    peak: f64,
    included: usize,
}

fn measure(samples: impl IntoIterator<Item = Option<f64>>, target: f64) -> Rate {
    let mut rate = Rate::default();
    let (mut elapsed, mut count) = (0., 0);
    for (i, sample) in samples.into_iter().enumerate() {
        let Some(ms) = sample.filter(|x| x.is_finite() && *x > 0.) else {
            // A capture can begin without a previous Present.
            rate.missing += usize::from(i != 0 || sample.is_some());
            (elapsed, count) = (0., 0);
            continue;
        };
        rate.valid += 1;
        rate.early += usize::from(ms * target < 990.);
        elapsed += ms;
        count += 1;
        if elapsed >= 1000. - 1e-8 {
            let fps = 1000. * count as f64 / elapsed;
            rate.blocks += 1;
            rate.included += count;
            rate.peak = rate.peak.max(fps);
            rate.above += usize::from(fps > target * 1.01);
            rate.below += usize::from(fps < target * 0.99);
            (elapsed, count) = (0., 0);
        }
    }
    rate
}

pub(super) struct Checked {
    source: Weak<Session>,
    index: usize,
    target: f64,
    rate: Rate,
    losses: Vec<String>,
}

impl Checked {
    fn current(&self, session: &Arc<Session>, index: usize, target: f64) -> bool {
        self.index == index && self.target == target && self.source.ptr_eq(&Arc::downgrade(session))
    }
}

fn check_current(app: &mut Desktop) {
    let session = &app.selected().data;
    let index = app.current.run;
    let run = &session.runs[index];
    if run.is_synthetic() {
        return;
    }
    let target = app.prefs.target;
    app.pacer.check = Some(Checked {
        source: Arc::downgrade(session),
        index,
        target,
        rate: measure(run.frames.iter().map(|f| f.present_ms), target),
        losses: series::losses(
            session,
            session
                .metadata
                .get("capture")
                .unwrap_or(&serde_json::Value::Null),
        ),
    });
}

pub(super) fn draw(app: &Desktop, cx: &mut Context<Desktop>) -> Div {
    let record = app.selected();
    let session = &record.data;
    let index = app.current.run;
    let run = &session.runs[index];
    let target = app.prefs.target;
    let pal = colors(cx);
    let lang = app.prefs.language;
    let paced = run
        .sensors
        .iter()
        .any(|s| s.key == "wait_ms" && s.name == "Pacing Wait");
    let mut header = row()
        .flex_wrap()
        .child(heading(
            if paced {
                lang.text("Pacer release rate")
            } else {
                lang.text("Present rate")
            },
            pal,
        ))
        .child(label(
            format!("{} FPS", crate::desktop::settings::rate_text(target)),
            14.,
            pal.accent,
        ));
    if !run.is_synthetic() {
        header = header.child(button(
            "pace-check-run",
            lang.text("Check this run"),
            false,
            true,
            cx,
            check_current,
        ));
    }
    let mut body = col().gap_1().child(header).child(caption(
        lang.message(
            "Full run  ·  {}",
            [records::comparison_label(record, index)],
        ),
        pal,
    ));
    if run.is_synthetic() {
        body = body.child(caption(
            lang.text(
                "Open a game recording in Analysis first. A simulation cannot verify a game limit.",
            ),
            pal,
        ));
    } else if let Some(checked) = app
        .pacer
        .check
        .as_ref()
        .filter(|c| c.current(session, index, target))
    {
        let r = &checked.rate;
        if r.blocks > 0 {
            body = body
                .child(row().flex_wrap()
                    .child(label(lang.message("{} of {} above target +1%", [r.above.to_string(), r.blocks.to_string()]), 13., if r.above == 0 { pal.green } else { pal.gold }))
                    .child(caption(lang.message("{} within ±1%  ·  {} below  ·  Fastest block {} FPS", [(r.blocks - r.above - r.below).to_string(), r.below.to_string(), format!("{:.2}",r.peak)]), pal)))
                .child(caption(lang.message("{} of {} intervals covered by complete blocks  ·  {} intervals over 1% shorter than budget", [r.included.to_string(), r.valid.to_string(), r.early.to_string()]), pal));
        } else {
            body = body.child(label(
                lang.text("Need a continuous second of usable intervals."),
                13.,
                pal.gold,
            ));
        }
        for reason in &checked.losses {
            body = body.child(label(
                lang.message("Unreliable recording · {}", [reason.to_owned()]),
                13.,
                pal.gold,
            ));
        }
        if r.missing != 0 || !session.warnings.is_empty() {
            body = body.child(label(lang.message("{} missing or invalid intervals  ·  {} recording warnings. Check the source before comparing.",[r.missing.to_string(),session.warnings.len().to_string()]), 13., pal.gold));
        }
        if (1..5).contains(&r.blocks) {
            body = body.child(caption(
                lang.text("Short sample. Record a longer repeatable scene."),
                pal,
            ));
        }
    }
    body.child(caption(lang.text("Each block ends at the first complete interval reaching one second. Gaps reset the block. Short bursts may average out. A slower game can stay under target even without a limiter."), pal))
        .child(caption(lang.text("For other games on NVIDIA, choose the game under Manage 3D settings → Program Settings → Max Frame Rate in NVIDIA Control Panel. Use one limiter at a time. RustCapX leaves driver settings unchanged."), pal))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_caps_and_initial_missing_interval() {
        let fps = 60000. / 1001.;
        let r = measure([None].into_iter().chain([Some(1000. / fps); 123]), fps);
        assert_eq!((r.valid, r.included, r.missing), (123, 120, 0));
        assert_eq!((r.blocks, r.above, r.below, r.early), (2, 0, 0, 0));
        assert!((r.peak - fps).abs() < 1e-9);
    }

    #[test]
    fn separate_bursts_from_sustained_excess_and_late_work() {
        let r = measure(
            [Some(5.), Some(15.)]
                .repeat(50)
                .into_iter()
                .chain([Some(5.); 200])
                .chain([Some(20.); 50]),
            100.,
        );
        assert_eq!((r.blocks, r.above, r.below, r.early), (3, 1, 1, 250));
        assert_eq!(r.peak, 200.);
    }

    #[test]
    fn never_join_across_missing_or_invalid_intervals() {
        let r = measure(
            [
                Some(800.),
                None,
                Some(700.),
                Some(0.),
                Some(600.),
                Some(f64::INFINITY),
                Some(550.),
                Some(f64::NAN),
                Some(500.),
            ],
            60.,
        );
        assert_eq!((r.missing, r.valid, r.blocks), (4, 5, 0));
    }

    #[test]
    fn check_action_uses_the_current_run_and_excludes_simulations() {
        use crate::model::{Frame, Run};
        let mut app = Desktop::default();
        let simulated = crate::pace_lab::Trial::new(100., &[10.; 100]).unwrap();
        app.open_session(simulated.comparison()).unwrap();
        check_current(&mut app);
        assert!(app.pacer.check.is_none());

        let run = Run {
            frames: vec![
                Frame {
                    present_ms: Some(10.),
                    ..Frame::default()
                };
                200
            ],
            ..Run::default()
        };
        app.open_session(Session {
            runs: vec![run],
            ..Session::default()
        })
        .unwrap();
        app.set_reference_fps(100.).unwrap();
        check_current(&mut app);
        let checked = app.pacer.check.as_ref().unwrap();
        assert!(checked.current(&app.selected().data, app.current.run, 100.));
        assert_eq!((checked.rate.blocks, checked.rate.above), (2, 0));
    }

    #[test]
    fn stale_recording_or_target_cannot_keep_a_result() {
        let mut source = Arc::new(Session::default());
        let result = Checked {
            source: Arc::downgrade(&source),
            index: 1,
            target: 60.,
            rate: Rate::default(),
            losses: Vec::new(),
        };
        assert!(result.current(&source, 1, 60.));
        assert!(!result.current(&source, 0, 60.));
        assert!(!result.current(&source, 1, 59.94));
        Arc::make_mut(&mut source).title = "Edited".to_owned();
        assert!(!result.current(&source, 1, 60.));
    }
}
