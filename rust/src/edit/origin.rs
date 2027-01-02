//! When the single runs of a session were recorded, and on which devices.
//!
//! A combined session has one date and one text for each device, which stand for all of its runs:
//! the date of the newest one and the names of all devices. Only its sources tell them apart.

use super::newest;
use super::provenance::{Record, gather, names};
use crate::model::Session;
use serde::Serialize;

/// What a session says about one of its runs. A text is empty if that is unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Origin {
    pub created: String,
    pub cpu: String,
    pub gpu: String,
}

/// The origin of every run, the same that it has when it is [extracted](super::extract).
pub(crate) fn origins(session: &Session) -> Vec<Origin> {
    let runs: Vec<usize> = (0..session.runs.len()).collect();
    let selected: Vec<_> = runs.iter().map(|&run| (session, run)).collect();
    of(&Record::group("", gather(&selected)), &runs)
}

/// The origins of some runs of a record, in this order.
///
/// What does not follow from its sources was entered by somebody for the whole group and counts for
/// each of its runs. Only a date gives way to that of the source, since it says when the group was
/// made.
fn of(record: &Record, runs: &[usize]) -> Vec<Origin> {
    let [cpu, gpu] = [0, 1].map(|device| {
        let own = &record.devices[device];
        (*own != names(&record.sources, device).join(" / ")).then(|| own.clone())
    });
    let dates = record.sources.iter();
    let dates = dates.map(|source| source.record.created.as_str());
    let is_dated = record.created != newest(dates);
    let entered = Origin {
        created: if is_dated {
            record.created.clone()
        } else {
            String::new()
        },
        cpu: cpu.clone().unwrap_or_default(),
        gpu: gpu.clone().unwrap_or_default(),
    };

    let mut origins = vec![entered; runs.len()];
    for source in &record.sources {
        // Where the runs of this source are in the list, and in the record they came from.
        let found = runs.iter().enumerate();
        let found = found.filter_map(|(place, &run)| {
            let position = source.position(&(run..run + 1))?;
            Some((place, position.start))
        });
        let (places, positions): (Vec<usize>, Vec<usize>) = found.unzip();
        for (place, own) in places.into_iter().zip(of(&source.record, &positions)) {
            let origin = &mut origins[place];
            if !own.created.is_empty() {
                origin.created = own.created;
            }
            if cpu.is_none() {
                origin.cpu = own.cpu;
            }
            if gpu.is_none() {
                origin.gpu = own.gpu;
            }
        }
    }
    origins
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{SOURCES, combine, combine_selected, extract};
    use crate::model::Run;
    use serde_json::json;

    /// A record of some runs that were made on one day with one card.
    fn record(day: &str, gpu: &str, runs: usize) -> Session {
        Session {
            title: gpu.into(),
            created: day.into(),
            cpu: format!("Processor of {gpu}"),
            gpu: gpu.into(),
            runs: vec![Run::default(); runs],
            ..Session::default()
        }
    }

    /// The origins of a session, which have to be those of its runs on their own.
    #[track_caller]
    fn checked(session: &Session) -> Vec<Origin> {
        let origins = origins(session);
        assert_eq!(origins.len(), session.runs.len());
        for (run, origin) in origins.iter().enumerate() {
            let alone = extract(session, vec![(run, Run::default())]);
            let alone = Origin {
                created: alone.created,
                cpu: alone.cpu,
                gpu: alone.gpu,
            };
            assert_eq!(*origin, alone, "run {}", run + 1);
        }
        origins
    }

    fn column(session: &Session, of: fn(&Origin) -> &String) -> Vec<String> {
        checked(session).iter().map(of).cloned().collect()
    }

    #[test]
    fn every_run_has_the_date_and_the_devices_of_its_record() {
        let old = record("2026-03-02", "RTX 3080", 1);
        let new = record("2026-12-30", "RTX 5080", 2);
        assert_eq!(column(&new, |own| &own.gpu), ["RTX 5080"; 2]);
        assert!(checked(&Session::default()).is_empty());

        let both = combine(&[&old, &new], "Upgrade").unwrap();
        let days = ["2026-03-02", "2026-12-30", "2026-12-30"];
        assert_eq!(column(&both, |own| &own.created), days);
        let cards = ["RTX 3080", "RTX 5080", "RTX 5080"];
        assert_eq!(column(&both, |own| &own.gpu), cards);
        let processors = cards.map(|card| format!("Processor of {card}"));
        assert_eq!(column(&both, |own| &own.cpu), processors);

        // Also through a group of groups, and when a group was split.
        let third = record("2026-11-05", "RX 9070 XT", 1);
        let nested = combine(&[&third, &both], "All").unwrap();
        let cards = ["RX 9070 XT", "RTX 3080", "RTX 5080", "RTX 5080"];
        assert_eq!(column(&nested, |own| &own.gpu), cards);
        let split = combine_selected(&[(&nested, 2), (&nested, 1)], "Split").unwrap();
        assert_eq!(column(&split, |own| &own.gpu), ["RTX 5080", "RTX 3080"]);
        let days = ["2026-12-30", "2026-03-02"];
        assert_eq!(column(&split, |own| &own.created), days);
    }

    #[test]
    fn what_somebody_entered_for_a_group_counts_for_its_runs() {
        let mut first = record("2026-03-02", "", 1);
        first.cpu.clear();
        let mut second = record("", "RTX 5080", 1);
        second.cpu.clear();
        let mut both = combine(&[&first, &second], "Both").unwrap();
        // No run gets what is only known about the other one.
        assert_eq!(column(&both, |own| &own.gpu), ["", "RTX 5080"]);
        assert_eq!(column(&both, |own| &own.created), ["2026-03-02", ""]);

        both.cpu = "Ryzen 7 9800X3D".into();
        assert_eq!(column(&both, |own| &own.cpu), ["Ryzen 7 9800X3D"; 2]);
        let third = record("2026-11-05", "RX 9070 XT", 1);
        let nested = combine(&[&both, &third], "All").unwrap();
        let processors = [
            "Ryzen 7 9800X3D",
            "Ryzen 7 9800X3D",
            "Processor of RX 9070 XT",
        ];
        assert_eq!(column(&nested, |own| &own.cpu), processors);
        // The day of the merge is later than that of a run, and better than none.
        both.created = "2026-12-31".into();
        let days = ["2026-03-02", "2026-12-31"];
        assert_eq!(column(&both, |own| &own.created), days);
    }

    #[test]
    fn a_list_of_sources_that_makes_no_sense_gives_no_run_a_wrong_origin() {
        let mut odd = record("2026-03-02", "RTX 3080", 2);
        let most = u64::MAX;
        for sources in [
            json!("text"),
            json!([null, 7, {}]),
            json!([{ "first_run": most, "run_count": 2, "gpu": "other" }]),
            json!([{ "first_run": 1, "run_count": u32::MAX, "gpu": "RTX 5080" }]),
            json!([{ "first_run": 0, "run_count": 1, "source_first_run": u32::MAX }]),
        ] {
            odd.metadata.insert(SOURCES.into(), sources);
            checked(&odd);
        }
    }
}
