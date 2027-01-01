//! Check the rate observed in a recording independently of the timer simulator.
//! Use disjoint spans of complete intervals. Never bridge missing data, round a
//! fractional target to an integer, or imply that a particular limiter ran.
use super::super::{records, theme::*};
use crate::model::Session;
use egui::Ui;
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

pub(super) fn draw(
    ui: &mut Ui,
    session: &Arc<Session>,
    index: usize,
    target: f64,
    check: &mut Option<Checked>,
) {
    ui.collapsing("Check a recorded frame limit", |ui| {
        let run = &session.runs[index];
        let pal = colors(ui);
        let paced = run.sensors.iter().any(|s| s.key == "wait_ms" && s.name == "Pacing Wait");
        ui.horizontal_wrapped(|ui| {
            section(ui, if paced { "Pacer release rate" } else { "Present rate" });
            badge(ui, &format!("{target:.4} FPS"), pal.trace);
            small(ui, format!("Full run  ·  {}  ·  {}", records::display_name(session), records::run_label(run, index)));
        });
        if run.is_synthetic() {
            small(ui, "Open a game recording in Analysis first. A simulation cannot verify a game limit.");
        } else if ui.add(secondary("Check this run")).clicked() {
            *check = Some(Checked {
                source: Arc::downgrade(session),
                index,
                target,
                rate: measure(run.frames.iter().map(|f| f.present_ms), target),
                losses: super::super::series::losses(session, session.metadata.get("capture").unwrap_or(&serde_json::Value::Null)),
            });
        }
        if let Some(checked) = check.as_ref().filter(|c| c.current(session, index, target)) {
            let r = &checked.rate;
            if r.blocks > 0 {
                ui.horizontal_wrapped(|ui| {
                    badge(ui, &format!("{} of {} above target +1%", r.above, r.blocks),
                        if r.above == 0 { pal.neutral } else { pal.gold });
                    small(ui, format!("{} within ±1%  ·  {} below  ·  Fastest block {:.2} FPS",
                        r.blocks - r.above - r.below, r.below, r.peak));
                });
                small(ui, format!("{} of {} intervals covered by complete blocks  ·  {} intervals over 1% shorter than budget", r.included, r.valid, r.early));
            } else {
                ui.colored_label(pal.gold, "Need a continuous second of usable intervals.");
            }
            for reason in &checked.losses {
                ui.colored_label(pal.gold, format!("Unreliable recording · {reason}"));
            }
            if r.missing != 0 || !session.warnings.is_empty() {
                ui.colored_label(pal.gold, format!("{} missing or invalid intervals  ·  {} recording warnings. Check the source before comparing.",r.missing,session.warnings.len()));
            }
            if (1..5).contains(&r.blocks) {
                small(ui, "Short sample. Record a longer repeatable scene.");
            }
        }
        small(ui, "Each block ends at the first complete interval reaching one second. Gaps reset the block. Short bursts may average out. A slower game can stay under target even without a limiter.");
        small(ui, "For other games on NVIDIA, choose the game under Manage 3D settings → Program Settings → Max Frame Rate in NVIDIA Control Panel. Use one limiter at a time. RustCapX leaves driver settings unchanged.");
    });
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
