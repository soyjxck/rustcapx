//! Recordings of devices that only exist in these tests. Nothing here loads a library or reads the
//! hardware.

use super::adapters::{Adapters, Counters};
use super::gpu::{Gpus, Identity, Metric, Nvml, Query, Reading, Refusal, available, memory_gb};
use super::system::{Cpu, IdleTime, Memory, PhysicalMemory};
use super::*;
use crate::system_info::gpus::Gpu;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::mpsc,
};

const SECOND: Duration = Duration::from_secs(1);

/// For threads that have to answer, on a PC that is busy with something else.
const PATIENCE: Duration = Duration::from_secs(20);

fn new_log() -> Log {
    Log::new(Instant::now(), SECOND)
}

/// Lets time pass for a log without waiting for it.
fn pass(log: &mut Log, seconds: u64) {
    log.origin -= Duration::from_secs(seconds);
}

/// Everything a log holds.
fn all(log: &Log) -> Vec<SensorTrack> {
    log.take()
}

/// What the user hears about a source if the recording ends now and no read is under way.
fn warnings(log: &Log, has_readings: bool) -> Vec<String> {
    let (end_s, patience_s) = (log.now(), log.patience_s());
    let mut state = log.state();
    state.health.finish(end_s, patience_s, false);
    let mut warnings = state.health.warnings("GPU", has_readings);
    for device in &mut state.devices {
        warnings.extend(device.warnings(end_s, patience_s));
    }
    warnings
}

/// Reads a source once and returns from when to when that took.
fn poll(source: &mut impl Source, log: &Log) -> Range<f64> {
    let began_s = log.now();
    source.poll(log);
    began_s..log.now()
}

/// Checks that a time is half-way from one read to another, whenever exactly they took place.
fn assert_middle(time_s: f64, [from, to]: [&Range<f64>; 2]) {
    let middle = from.start.midpoint(to.start)..=from.end.midpoint(to.end);
    assert!(middle.contains(&time_s), "{time_s} is not in {middle:?}");
}

fn values(track: &SensorTrack) -> Vec<Option<f64>> {
    track.samples.iter().map(|sample| sample.value).collect()
}

fn times(track: &SensorTrack) -> Vec<f64> {
    track.samples.iter().map(|sample| sample.time_s).collect()
}

fn labels(track: &SensorTrack) -> [&str; 4] {
    [&track.key, &track.name, &track.kind, &track.unit]
}

fn load(name: &str) -> [SensorTrack; 1] {
    [track(format!("/test/{name}/load/0"), name, "Load", "%")]
}

/// Gives a sensor as many samples as it can hold, one for every second.
fn fill_up(log: &Log, place: usize) {
    let sample = |second: usize| Sample {
        time_s: second as f64,
        value: Some(1.0),
    };
    let samples = (0..MAX_SAMPLES).map(sample).collect();
    log.state().sensors[place].track.samples = samples;
}

mod log {
    use super::*;

    #[test]
    fn a_monitor_retains_only_the_latest_read_including_gaps() {
        let mut log = new_log();
        log.monitor_only = true;
        let index = log.add(load("gpu"));
        for n in 0..32 {
            log.record(index, || [Some(n as f64)]);
            assert_eq!(values(&log.latest()[0]), [Some(n as f64)]);
        }
        log.record(index, || [None]);
        assert_eq!(values(&all(&log)[0]), [None]);
    }

    #[test]
    fn a_monitor_places_an_average_like_a_recording() {
        let mut log = new_log();
        log.monitor_only = true;
        let place = log.add(load("a"));
        for (since_s, value) in [(1.0, Some(10.0)), (3.0, None), (5.0, Some(30.0))] {
            let read_s = since_s + 2.0;
            log.write(place, read_s..read_s, Some(since_s), [value]);
            let state = log.state();
            let samples = &state.sensors[place].track.samples;
            let time_s = since_s + 1.0;
            assert_eq!(*samples, [Sample { time_s, value }]);
        }
    }

    #[test]
    fn an_average_is_in_the_middle_of_its_time() {
        let log = new_log();
        let place = log.add([load("average"), load("moment")].concat());
        let write = |read: Range<f64>, since_s: Option<f64>, value: Option<f64>| {
            log.write(place, read.clone(), since_s, [value]);
            log.write(place + 1, read, None, [value]);
        };
        write(2.0..2.0, Some(1.0), Some(10.0));
        // This read came late, so there is more time to be the average of.
        write(4.5..4.5, Some(2.0), Some(20.0));
        // This one failed. The next one is about the time of both.
        write(5.5..5.5, Some(4.5), None);
        write(6.5..6.5, Some(4.5), Some(30.0));
        // This one took too long. Nobody knows when it was made, so no average begins with it.
        write(7.5..8.25, Some(6.5), Some(40.0));
        write(9.0..9.0, None, None);
        write(10.0..10.0, Some(9.0), Some(50.0));

        let tracks = all(&log);
        assert_eq!(times(&tracks[0]), [1.5, 3.25, 5.0, 5.5, 7.375, 9.0, 9.5]);
        // The values of a moment stay where they were read.
        assert_eq!(times(&tracks[1]), [2.0, 4.5, 5.5, 6.5, 8.25, 9.0, 10.0]);
        // 0 stands for a gap.
        let read = [10.0, 20.0, 0.0, 30.0, 0.0, 0.0, 50.0];
        let read = read.map(|value| (value > 0.0).then_some(value));
        for track in &tracks {
            assert_eq!(values(track), read);
            assert!(times(track).is_sorted_by(|a, b| a < b));
        }
    }

    #[test]
    fn an_average_is_out_of_date_with_its_read_and_not_with_its_time() {
        let mut log = Log::new(Instant::now(), MAX_INTERVAL);
        let place = log.add(load("a"));
        pass(&mut log, 20);
        let read_s = log.now();
        log.write(place, read_s..read_s, Some(read_s - 14.0), [Some(50.0)]);

        // Its time is 17 s ago, which is more than three intervals.
        pass(&mut log, 10);
        assert_eq!(values(&log.latest()[0]), [Some(50.0)]);
        assert!(log.now() - log.latest()[0].samples[0].time_s > 15.0);
        pass(&mut log, 6);
        assert_eq!(values(&log.latest()[0]), [None]);
    }

    #[test]
    fn a_source_is_only_noticed_after_a_long_silence() {
        let mut log = new_log();
        let place = log.add(load("a"));
        log.record(place, || [Some(1.0)]);
        // The PC sleeps, which is nobody's fault.
        pass(&mut log, 20);
        log.record(place, || [None]);
        pass(&mut log, 1);
        log.record(place, || [Some(2.0)]);
        assert!(warnings(&log, true).is_empty());

        log.record(place, || [None]);
        pass(&mut log, 20);
        log.record(place, || [None]);
        log.record(place, || [Some(3.0)]);
        let warnings = warnings(&log, true);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].starts_with("GPU readings are missing for 2"));
        assert!(warnings[0].contains(&Cause::Failed.to_string()));
    }

    #[test]
    fn a_sensor_is_a_track_from_its_first_value_on() {
        let log = new_log();
        let place = log.add([load("a"), load("b")].concat());
        log.record(place, || [None, Some(1.0)]);
        log.record(place, || [None, None]);
        log.record(place, || [Some(f64::NAN), Some(3.0)]);
        assert_eq!(log.latest().len(), 1);

        log.record(place, || [Some(4.0), Some(4.0)]);
        let tracks = all(&log);
        assert_eq!(
            tracks.iter().map(|track| &track.name).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(values(&tracks[0]), [Some(4.0)]);
        assert_eq!(values(&tracks[1]), [Some(1.0), None, Some(3.0), Some(4.0)]);
        // They were read together.
        assert_eq!(tracks[0].samples[0].time_s, tracks[1].samples[3].time_s);
    }

    #[test]
    fn an_old_reading_never_looks_like_a_current_one() {
        let mut log = new_log();
        let place = log.add(load("a"));
        assert!(log.latest().is_empty());
        log.record(place, || [Some(1.0)]);
        log.record(place, || [Some(2.0)]);
        assert_eq!(values(&log.latest()[0]), [Some(2.0)]);
        assert_eq!(
            labels(&log.latest()[0]),
            ["/test/a/load/0", "a", "Load", "%"]
        );

        // The last read had no answer.
        log.record(place, || [None]);
        assert_eq!(values(&log.latest()[0]), [None]);

        // There was no read for a while.
        log.record(place, || [Some(3.0)]);
        pass(&mut log, 10);
        let latest = log.latest();
        assert_eq!(values(&latest[0]), [None]);
        assert!(latest[0].samples[0].time_s >= 10.0);

        // The recording keeps what was read.
        assert_eq!(
            values(&all(&log)[0]),
            [Some(1.0), Some(2.0), None, Some(3.0)]
        );
    }

    #[test]
    fn a_source_that_was_slowed_down_is_out_of_date_later() {
        let mut log = Log::new(Instant::now(), MIN_INTERVAL);
        log.slow_down(COUNTER_PERIOD);
        assert_eq!(log.period(), COUNTER_PERIOD);
        // It never gets faster.
        log.slow_down(MIN_INTERVAL);
        assert_eq!(log.period(), COUNTER_PERIOD);

        let place = log.add(load("a"));
        log.record(place, || [Some(1.0)]);
        pass(&mut log, 2);
        assert_eq!(values(&log.latest()[0]), [Some(1.0)]);
        pass(&mut log, 2);
        assert_eq!(values(&log.latest()[0]), [None]);
    }

    #[test]
    fn a_read_that_takes_too_long_is_a_gap() {
        let log = new_log();
        let place = log.add(load("a"));
        log.record(place, || [Some(1.0)]);
        let answered = log.record(place, || {
            thread::sleep(Duration::from_secs_f64(MAX_READ_S + 0.05));
            [Some(2.0)]
        });
        assert!(answered, "late is not the same as lost");
        assert_eq!(values(&all(&log)[0]), [Some(1.0), None]);
    }

    #[test]
    fn nothing_is_added_after_the_end() {
        let log = new_log();
        let place = log.add([load("a"), load("b")].concat());
        log.record(place, || [Some(1.0), None]);
        let tracks = all(&log);
        assert_eq!(tracks.len(), 1);
        assert_eq!(values(&tracks[0]), [Some(1.0)]);

        // The answer of a driver that hung until now, and an average that began before the end.
        log.record(place, || [Some(3.0), Some(3.0)]);
        log.write(place, 9.0..9.0, Some(0.0), [Some(4.0), Some(4.0)]);
        assert!(all(&log).is_empty());
    }

    #[test]
    fn a_forgotten_recording_keeps_its_newest_readings() {
        let log = new_log();
        let place = log.add(load("a"));
        assert_eq!(log.kept_s(), None);
        fill_up(&log, place);
        log.record(place, || [Some(2.0)]);
        // The oldest quarter is gone.
        let first_s = (MAX_SAMPLES / 4) as f64;
        assert_eq!(log.kept_s(), Some(first_s));
        let tracks = all(&log);
        let samples = &tracks[0].samples;
        assert_eq!(samples.len(), MAX_SAMPLES - MAX_SAMPLES / 4 + 1);
        assert_eq!(samples[0].time_s, first_s);
        assert_eq!(samples.last().unwrap().value, Some(2.0));
    }
}

mod system {
    use super::*;

    /// An idle counter with an answer for every collection. None is a collection that fails.
    struct Idle {
        answers: VecDeque<Option<f64>>,
        percent: Option<f64>,
    }

    impl IdleTime for Idle {
        fn collect(&mut self) -> bool {
            let answer = self.answers.pop_front().flatten();
            self.percent = answer.or(self.percent);
            answer.is_some()
        }

        fn percent(&self) -> Option<f64> {
            self.percent
        }
    }

    fn cpu<const N: usize>(log: &Log, answers: [Option<f64>; N]) -> Cpu<Idle> {
        let idle = Idle {
            answers: answers.into(),
            percent: None,
        };
        Cpu::new(log, idle)
    }

    #[test]
    fn the_cpu_is_busy_while_it_is_not_idle() {
        let log = new_log();
        // The first collection has none before it to compare with.
        let mut cpu = cpu(&log, [Some(50.0), Some(75.0), Some(0.0), None, Some(100.5)]);
        for _ in 0..5 {
            cpu.poll(&log);
        }
        let tracks = all(&log);
        assert_eq!(tracks.len(), 1);
        assert_eq!(
            labels(&tracks[0]),
            ["/cpu/0/load/0", "CPU Total", "Load", "%"]
        );
        assert_eq!(
            values(&tracks[0]),
            [Some(25.0), Some(100.0), None, Some(0.0)]
        );
    }

    #[test]
    fn a_counter_that_stands_still_is_not_a_full_load() {
        let log = new_log();
        let mut cpu = cpu(&log, [0.0, 0.0, 0.0, 40.0, 0.0].map(Some));
        for _ in 0..3 {
            cpu.poll(&log);
        }
        assert!(log.latest().is_empty());
        cpu.poll(&log);
        cpu.poll(&log);
        assert_eq!(values(&all(&log)[0]), [Some(60.0), Some(100.0)]);
    }

    #[test]
    fn a_pc_that_slept_was_not_busy() {
        let mut log = new_log();
        let mut cpu = cpu(&log, [90.0, 90.0, 1.0, 90.0].map(Some));
        cpu.poll(&log);
        cpu.poll(&log);
        pass(&mut log, 10);
        cpu.poll(&log);
        cpu.poll(&log);
        assert_eq!(values(&all(&log)[0]), [Some(10.0), None, Some(10.0)]);
    }

    #[test]
    fn a_load_is_in_the_middle_of_the_time_since_the_last_collection() {
        let mut log = Log::new(Instant::now(), MAX_INTERVAL);
        let mut cpu = cpu(&log, [Some(1.0), Some(75.0), Some(20.0), None, Some(40.0)]);
        let mut reads = vec![poll(&mut cpu, &log)];
        // One collection alone tells no load.
        assert!(log.latest().is_empty());
        // The third one comes late.
        for seconds in [5, 12, 5, 5] {
            pass(&mut log, seconds);
            reads.push(poll(&mut cpu, &log));
        }

        let tracks = all(&log);
        let loads = [Some(25.0), Some(80.0), None, Some(60.0)];
        assert_eq!(values(&tracks[0]), loads);
        let times = times(&tracks[0]);
        assert_middle(times[0], [&reads[0], &reads[1]]);
        assert_middle(times[1], [&reads[1], &reads[2]]);
        assert_middle(times[2], [&reads[2], &reads[3]]);
        // The collection before this one failed, so the load is about the time of both.
        assert_middle(times[3], [&reads[2], &reads[4]]);
        assert!(times.is_sorted_by(|a, b| a < b));
    }

    #[test]
    fn no_load_begins_with_a_collection_that_took_too_long() {
        /// Is idle for 40 % of the time and pauses before it answers.
        struct Slow(VecDeque<f64>);

        impl IdleTime for Slow {
            fn collect(&mut self) -> bool {
                let pause_s = self.0.pop_front().unwrap_or_default();
                thread::sleep(Duration::from_secs_f64(pause_s));
                true
            }

            fn percent(&self) -> Option<f64> {
                Some(40.0)
            }
        }

        let log = new_log();
        let slow = Slow(VecDeque::from([0.0, 0.0, MAX_READ_S + 0.05, 0.0, 0.0]));
        let mut cpu = Cpu::new(&log, slow);
        let reads: Vec<_> = (0..5).map(|_| poll(&mut cpu, &log)).collect();
        let tracks = all(&log);
        // Nobody knows when the third collection was made. It is a gap, and the fourth one can only
        // be the beginning of the fifth.
        assert_eq!(values(&tracks[0]), [Some(60.0), None, Some(60.0)]);
        assert_middle(times(&tracks[0])[2], [&reads[3], &reads[4]]);
    }

    #[test]
    fn a_cpu_without_a_load_has_a_reason() {
        let still = [0.0; 6].map(Some);
        for (answers, cause) in [(still, Cause::StandsStill), ([None; 6], Cause::Failed)] {
            let mut log = new_log();
            let mut cpu = cpu(&log, answers);
            for _ in answers {
                cpu.poll(&log);
                pass(&mut log, 1);
            }
            assert!(all(&log).is_empty());
            let warnings = warnings(&log, false);
            assert_eq!(warnings.len(), 1);
            assert!(warnings[0].contains(&cause.to_string()), "{warnings:?}");
        }
    }

    /// Answers with these GB of all and of the available memory, one after the other.
    fn memory<const N: usize>(
        log: &Log,
        sizes: [(u64, u64); N],
    ) -> Memory<impl FnMut() -> Option<PhysicalMemory> + use<N>> {
        const GIB: u64 = 1 << 30;
        let mut sizes = VecDeque::from(sizes);
        Memory::new(log, move || {
            let (total, available) = sizes.pop_front()?;
            Some(PhysicalMemory {
                total: total * GIB,
                available: available * GIB,
            })
        })
    }

    #[test]
    fn memory_in_use_is_what_is_not_available() {
        let log = new_log();
        // The second and the third answer cannot be true, and there is no fifth one.
        let mut memory = memory(&log, [(64, 48), (0, 0), (64, 65), (64, 32)]);
        for _ in 0..5 {
            memory.poll(&log);
        }
        let tracks = all(&log);
        assert_eq!(
            tracks.iter().map(labels).collect::<Vec<_>>(),
            [
                ["/ram/data/0", "RAM Used", "Data", "GB"],
                ["/ram/load/0", "RAM Usage", "Load", "%"],
                ["/ram/data/1", "RAM Total", "Data", "GB"],
            ]
        );
        let read = [[16.0, 32.0], [25.0, 50.0], [64.0, 64.0]];
        for (track, [a, b]) in tracks.iter().zip(read) {
            assert_eq!(values(track), [Some(a), None, None, Some(b), None]);
            // One answer is about one moment.
            assert_eq!(times(track), times(&tracks[0]));
        }
    }

    #[test]
    fn a_size_that_cannot_be_true_is_no_answer() {
        let mut log = new_log();
        let mut memory = memory(&log, [(64, 65); 6]);
        for _ in 0..6 {
            memory.poll(&log);
            pass(&mut log, 1);
        }
        assert!(all(&log).is_empty());
        let warnings = warnings(&log, false);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains(&Cause::Failed.to_string()));
    }
}

mod gpu {
    use super::*;

    const LOAD: usize = Metric::Load as usize;
    const POWER: usize = Metric::Power as usize;
    const MEMORY_TOTAL: usize = Metric::MemoryTotal as usize;
    const FAN_TARGET: usize = Metric::FanTarget as usize;

    /// How many sensors a card has.
    const SENSORS: usize = 8;

    #[derive(Clone)]
    pub(super) struct Card {
        identity: Identity,
        values: [Option<f64>; SENSORS],
    }

    /// The cards of a PC, which change while they are read, how often NVML was opened and closed,
    /// and what the cards were asked.
    #[derive(Default)]
    struct Pc {
        cards: Vec<Card>,
        opened: usize,
        closed: usize,
        asked: Vec<Query>,
    }

    pub(super) struct Session(Rc<RefCell<Pc>>);

    impl Nvml for Session {
        fn cards(&self) -> Vec<Identity> {
            let pc = self.0.borrow();
            pc.cards.iter().map(|card| card.identity.clone()).collect()
        }

        fn query(&self, place: usize, query: Query, reading: &mut Reading) {
            let mut pc = self.0.borrow_mut();
            pc.asked.push(query);
            let metrics: &[Metric] = match query {
                Query::Load => &[Metric::Load],
                Query::Temperature => &[Metric::Temperature],
                Query::Power => &[Metric::Power],
                Query::Memory => &[Metric::MemoryUsed, Metric::MemoryTotal],
                Query::CoreClock => &[Metric::CoreClock],
                Query::MemoryClock => &[Metric::MemoryClock],
                Query::FanTarget => &[Metric::FanTarget],
            };
            let card = pc.cards.get(place);
            for &metric in metrics {
                reading.set(metric, card.and_then(|card| card.values[metric as usize]));
            }
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            self.0.borrow_mut().closed += 1;
        }
    }

    pub(super) fn card(address: &str, uuid: &str, load: f64) -> Card {
        Card {
            identity: Identity {
                address: address.into(),
                uuid: Some(uuid.into()),
                model: Some("NVIDIA GeForce RTX 4090".into()),
            },
            values: [load, 60.0, 300.0, 8.0, 2700.0, 10501.0, 24.0, 35.0].map(Some),
        }
    }

    /// What is left of a card whose driver only knows these of its values.
    fn only(known: &[usize]) -> [Option<f64>; SENSORS] {
        let mut values = [None; SENSORS];
        for &metric in known {
            values[metric] = card("", "", 10.0).values[metric];
        }
        values
    }

    fn pc(cards: &[Card]) -> Rc<RefCell<Pc>> {
        Rc::new(RefCell::new(Pc {
            cards: cards.to_vec(),
            ..Default::default()
        }))
    }

    /// A session of a PC that nobody changes.
    pub(super) fn session(cards: Vec<Card>) -> Session {
        Session(pc(&cards))
    }

    /// Opens NVML on a PC.
    fn nvml(pc: &Rc<RefCell<Pc>>) -> impl FnMut() -> Result<Session, Refusal> + use<> {
        let pc = Rc::clone(pc);
        move || {
            pc.borrow_mut().opened += 1;
            Ok(Session(Rc::clone(&pc)))
        }
    }

    fn open(log: &Log, pc: &Rc<RefCell<Pc>>) -> Result<impl Source + use<>, Refusal> {
        Gpus::open(log, nvml(pc))
    }

    /// The tracks of one kind and unit, by the address in their key.
    fn loads(tracks: &[SensorTrack]) -> Vec<(&str, Vec<Option<f64>>)> {
        let loads = tracks.iter().filter(|track| track.kind == "Load");
        loads
            .map(|track| (track.key.split('/').nth(2).unwrap(), values(track)))
            .collect()
    }

    #[test]
    fn the_readings_are_named_as_in_records_of_capframex() {
        let pc = pc(&[card("0000:01:00.0", "GPU-a", 97.0)]);
        let log = new_log();
        open(&log, &pc).unwrap().poll(&log);
        let tracks = all(&log);
        assert_eq!(
            tracks.iter().map(labels).collect::<Vec<_>>(),
            [
                ["/gpu-nvidia/0000:01:00.0/load/0", "GPU Core", "Load", "%"],
                [
                    "/gpu-nvidia/0000:01:00.0/temperature/0",
                    "GPU Core",
                    "Temperature",
                    "°C"
                ],
                [
                    "/gpu-nvidia/0000:01:00.0/power/0",
                    "GPU Power",
                    "Power",
                    "W"
                ],
                [
                    "/gpu-nvidia/0000:01:00.0/data/0",
                    "GPU Memory Used",
                    "Data",
                    "GB"
                ],
                [
                    "/gpu-nvidia/0000:01:00.0/clock/0",
                    "GPU Core",
                    "Clock",
                    "MHz"
                ],
                [
                    "/gpu-nvidia/0000:01:00.0/clock/1",
                    "GPU Memory",
                    "Clock",
                    "MHz"
                ],
                [
                    "/gpu-nvidia/0000:01:00.0/data/1",
                    "GPU Memory Total",
                    "Data",
                    "GB"
                ],
                [
                    "/gpu-nvidia/0000:01:00.0/control/0",
                    "GPU Fan Target",
                    "Control",
                    "%"
                ],
            ]
        );
        let read = [97.0, 60.0, 300.0, 8.0, 2700.0, 10501.0, 24.0, 35.0];
        for (track, value) in tracks.iter().zip(read) {
            assert_eq!(values(track), [Some(value)]);
            assert_eq!(track.samples[0].time_s, tracks[0].samples[0].time_s);
        }
        // A record can be shared, so it must not tell which card this is among all.
        assert!(!format!("{tracks:?}").contains("GPU-a"));
    }

    #[test]
    fn what_nvml_averages_itself_is_not_moved_by_a_guess() {
        let pc = pc(&[card("0000:01:00.0", "GPU-a", 97.0)]);
        let mut log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        poll(&mut gpus, &log);
        pass(&mut log, 1);
        let read = poll(&mut gpus, &log);
        let tracks = all(&log);
        assert_eq!(tracks.len(), SENSORS);
        for track in &tracks {
            let time_s = times(track)[1];
            assert!((read.start..=read.end).contains(&time_s), "{track:?}");
        }
    }

    #[test]
    fn the_memory_in_use_and_its_size_are_from_one_query() {
        let pc = pc(&[card("0000:01:00.0", "GPU-a", 97.0)]);
        let log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        pc.borrow_mut().asked.clear();
        gpus.poll(&log);
        let asked = pc.borrow().asked.clone();
        let memory = asked.iter().filter(|&&query| query == Query::Memory);
        assert_eq!(memory.count(), 1);
        // One query tells two of the values, and nothing is asked twice.
        assert_eq!(asked.len(), SENSORS - 1);

        // How full the memory is does not become a load of it.
        let mut loads = all(&log);
        loads.retain(|track| track.kind == "Load");
        assert_eq!(loads.len(), 1);
        assert_eq!(loads[0].name, "GPU Core");
    }

    #[test]
    fn a_fan_target_is_taken_as_it_is_and_is_no_speed() {
        let pc = pc(&[card("0000:01:00.0", "GPU-a", 97.0)]);
        let log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        // It has to stand still, then to run faster than usual, and once nobody knows.
        let targets = [Some(0.0), Some(115.0), None, Some(40.0)];
        for target in targets {
            pc.borrow_mut().cards[0].values[FAN_TARGET] = target;
            gpus.poll(&log);
        }
        let tracks = all(&log);
        let fan = &tracks[FAN_TARGET];
        assert_eq!(fan.name, "GPU Fan Target");
        assert_eq!(values(fan), targets);
        // Nothing is the speed of a fan, and this does not pass for the load of the card.
        assert!(tracks.iter().all(|track| track.unit != "RPM"));
        assert!(!crate::sensors::is_gpu_load(fan));
    }

    #[test]
    fn numbers_of_nvml_are_kept_unless_one_is_not_available() {
        for (number, value) in [
            (0, Some(0.0)),
            (115, Some(115.0)),
            // It has no sign.
            (u32::MAX - 1, Some(4_294_967_294.0)),
            (u32::MAX, None),
        ] {
            assert_eq!(available(number), value);
        }
    }

    #[test]
    fn the_size_of_a_memory_has_to_fit_what_is_in_use() {
        const GIB: u64 = 1 << 30;
        const UNKNOWN: u64 = u64::MAX;
        for (used, total, expected) in [
            (8 * GIB, 24 * GIB, [Some(8.0), Some(24.0)]),
            (0, 24 * GIB, [Some(0.0), Some(24.0)]),
            (24 * GIB, 24 * GIB, [Some(24.0), Some(24.0)]),
            (25 * GIB, 24 * GIB, [Some(25.0), None]),
            (8 * GIB, 0, [Some(8.0), None]),
            (8 * GIB, UNKNOWN, [Some(8.0), None]),
            (UNKNOWN, 24 * GIB, [None, Some(24.0)]),
            (UNKNOWN, UNKNOWN, [None, None]),
        ] {
            assert_eq!(memory_gb(used, total), expected);
        }
    }

    #[test]
    fn a_query_without_an_answer_is_a_gap_and_an_unknown_one_no_track() {
        let pc = pc(&[card("0000:01:00.0", "GPU-a", 97.0)]);
        for unknown in [LOAD, FAN_TARGET] {
            pc.borrow_mut().cards[0].values[unknown] = None;
        }
        let log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        for power in [Some(300.0), None, Some(310.0)] {
            pc.borrow_mut().cards[0].values[POWER] = power;
            gpus.poll(&log);
        }
        let tracks = all(&log);
        assert_eq!(tracks.len(), SENSORS - 2);
        let power = tracks.iter().find(|track| track.unit == "W").unwrap();
        assert_eq!(values(power), [Some(300.0), None, Some(310.0)]);
        assert_eq!(pc.borrow().opened, 1);
    }

    #[test]
    fn nothing_is_asked_after_the_end() {
        let pc = pc(&[card("0000:01:00.0", "GPU-a", 97.0)]);
        let log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        pc.borrow_mut().asked.clear();
        log.stop.store(true, Ordering::Relaxed);
        gpus.poll(&log);
        assert!(pc.borrow().asked.is_empty());
        // The driver has done nothing wrong, so its session is kept.
        assert_eq!(pc.borrow().closed, 0);
    }

    #[test]
    fn a_card_that_fails_leaves_the_other_one_alone() {
        let pc = pc(&[
            card("0000:41:00.0", "GPU-b", 20.0),
            card("0000:01:00.0", "GPU-a", 10.0),
        ]);
        let log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        gpus.poll(&log);
        pc.borrow_mut().cards[0].values = [None; SENSORS];
        gpus.poll(&log);
        let tracks = all(&log);
        assert_eq!(
            loads(&tracks),
            [
                ("0000:01:00.0", vec![Some(10.0), Some(10.0)]),
                ("0000:41:00.0", vec![Some(20.0), None]),
            ]
        );
        assert_eq!(tracks[0].name, "GPU Core");
        assert_eq!(tracks[SENSORS].name, "GPU1 Core");
        assert_eq!(pc.borrow().closed, 0);
    }

    #[test]
    fn a_card_that_is_lost_beside_another_one_is_looked_for_and_reported() {
        let pc = pc(&[
            card("0000:01:00.0", "GPU-a", 90.0),
            card("0000:41:00.0", "GPU-b", 5.0),
        ]);
        let mut log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        gpus.poll(&log);
        pc.borrow_mut().cards[1].values = [None; SENSORS];
        for _ in 0..40 {
            pass(&mut log, 1);
            gpus.poll(&log);
        }
        // Once at the start, and then after 5, 10 and 20 seconds, as for a card that is alone.
        assert_eq!((pc.borrow().opened, pc.borrow().closed), (4, 3));
        let told = warnings(&log, true);
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].starts_with("GPU1 readings are missing for 39 s. "));
        assert!(told[0].contains(&Cause::Failed.to_string()));
        // That costs the other one nothing.
        let tracks = all(&log);
        assert_eq!(values(&tracks[LOAD]), [Some(90.0); 41]);
        assert_eq!(values(&tracks[SENSORS + LOAD])[..2], [Some(5.0), None]);
    }

    #[test]
    fn a_full_restart_of_nvml_waits_until_no_card_answers() {
        let working = card("0000:01:00.0", "GPU-a", 90.0);
        let pc = pc(&[working.clone(), card("0000:41:00.0", "GPU-b", 5.0)]);
        let is_back = Rc::new(Cell::new(false));
        let open = {
            let (pc, is_back) = (Rc::clone(&pc), Rc::clone(&is_back));
            move || {
                let mut state = pc.borrow_mut();
                // NVML looks for its cards again when nobody else has a session.
                if is_back.get() && state.opened == state.closed {
                    state.cards[0] = working.clone();
                }
                state.opened += 1;
                Ok(Session(Rc::clone(&pc)))
            }
        };
        let mut log = new_log();
        let mut gpus = Gpus::open(&log, open).unwrap();
        gpus.poll(&log);
        pc.borrow_mut().cards[0].values = [None; SENSORS];
        gpus.poll(&log);
        is_back.set(true);
        for _ in 0..20 {
            pass(&mut log, 1);
            gpus.poll(&log);
        }
        assert_eq!((pc.borrow().opened, pc.borrow().closed), (3, 2));
        // Only a complete outage warrants dropping the last open session.
        pc.borrow_mut().cards[1].values = [None; SENSORS];
        gpus.poll(&log);
        assert_eq!(pc.borrow().closed, 3);
        pass(&mut log, 6);
        gpus.poll(&log);
        assert_eq!(pc.borrow().opened, 4);
        let tracks = all(&log);
        let first = values(&tracks[LOAD]);
        assert_eq!(first[1..23], [None; 22]);
        assert_eq!(first[23], Some(90.0));
        assert_eq!(values(&tracks[SENSORS + LOAD])[..22], [Some(5.0); 22]);
    }

    #[test]
    fn a_session_that_cannot_be_replaced_goes_on_for_the_other_card() {
        let pc = pc(&[
            card("0000:01:00.0", "GPU-a", 90.0),
            card("0000:41:00.0", "GPU-b", 5.0),
        ]);
        let open = {
            let pc = Rc::clone(&pc);
            move || {
                let mut state = pc.borrow_mut();
                state.opened += 1;
                if state.opened > 1 {
                    return Err(Refusal::Failed(999));
                }
                Ok(Session(Rc::clone(&pc)))
            }
        };
        let mut log = new_log();
        let mut gpus = Gpus::open(&log, open).unwrap();
        gpus.poll(&log);
        pc.borrow_mut().cards[0].values = [None; SENSORS];
        for _ in 0..40 {
            pass(&mut log, 1);
            gpus.poll(&log);
        }
        assert_eq!((pc.borrow().opened, pc.borrow().closed), (4, 0));
        assert_eq!(values(&all(&log)[SENSORS + LOAD]), [Some(5.0); 41]);
        let told = warnings(&log, true);
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].starts_with("First GPU readings are missing for 39 s. "));
    }

    #[test]
    fn an_incomplete_replacement_never_interrupts_the_working_card() {
        let first = card("0000:01:00.0", "GPU-a", 90.0);
        let second = card("0000:41:00.0", "GPU-b", 5.0);
        let original = pc(&[first.clone(), second.clone()]);
        let silent = Card {
            values: only(&[MEMORY_TOTAL, FAN_TARGET]),
            ..second.clone()
        };
        let mut sessions = [
            Session(Rc::clone(&original)),
            session(vec![first.clone()]),
            session(vec![silent, first.clone()]),
            session(vec![second, first]),
        ]
        .into_iter();
        let mut log = new_log();
        let mut gpus = Gpus::open(&log, || sessions.next().ok_or(Refusal::NoCard)).unwrap();
        gpus.poll(&log);
        original.borrow_mut().cards[0].values = [None; SENSORS];
        gpus.poll(&log);
        // The first replacement omits the working card and the second cannot read it.
        // Only the third can read both cards, and it lists them in reverse order.
        for seconds in [6, 11, 21] {
            pass(&mut log, seconds);
            gpus.poll(&log);
        }
        let tracks = all(&log);
        assert_eq!(
            values(&tracks[LOAD]),
            [Some(90.0), None, None, None, Some(90.0)]
        );
        assert_eq!(values(&tracks[SENSORS + LOAD]), [Some(5.0); 5]);
    }

    #[test]
    fn cards_that_are_silent_together_are_one_outage() {
        let cards = [
            card("0000:01:00.0", "GPU-a", 90.0),
            card("0000:41:00.0", "GPU-b", 5.0),
        ];
        let pc = pc(&cards);
        let mut log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        gpus.poll(&log);
        for card in &mut pc.borrow_mut().cards {
            card.values = [None; SENSORS];
        }
        for _ in 0..4 {
            pass(&mut log, 1);
            gpus.poll(&log);
        }
        // Only the second one comes back.
        pc.borrow_mut().cards[1] = cards[1].clone();
        for _ in 0..8 {
            pass(&mut log, 1);
            gpus.poll(&log);
        }
        let told = warnings(&log, true);
        assert_eq!(told.len(), 2, "{told:?}");
        assert!(told[0].starts_with("GPU readings are missing for 5 s. "));
        assert!(told[1].starts_with("First GPU readings are missing for 6 s. "));
    }

    #[test]
    fn a_new_session_finds_every_card_again_in_another_order() {
        let cards = [
            card("0000:01:00.0", "GPU-a", 10.0),
            card("0000:41:00.0", "GPU-b", 20.0),
        ];
        let pc = pc(&cards);
        let mut log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        gpus.poll(&log);

        // The driver restarts: no card answers, and later NVML lists them the other way round.
        for card in &mut pc.borrow_mut().cards {
            card.values = [None; SENSORS];
        }
        gpus.poll(&log);
        assert_eq!((pc.borrow().opened, pc.borrow().closed), (1, 1));
        pc.borrow_mut().cards = cards.into_iter().rev().collect();

        // It is left alone for a while.
        gpus.poll(&log);
        assert_eq!(pc.borrow().opened, 1);
        pass(&mut log, 6);
        gpus.poll(&log);
        assert_eq!((pc.borrow().opened, pc.borrow().closed), (2, 1));
        assert_eq!(
            loads(&all(&log)),
            [
                ("0000:01:00.0", vec![Some(10.0), None, None, Some(10.0)]),
                ("0000:41:00.0", vec![Some(20.0), None, None, Some(20.0)]),
            ]
        );
    }

    #[test]
    fn a_driver_that_does_not_come_back_is_asked_less_and_less() {
        let pc = pc(&[card("0000:01:00.0", "GPU-a", 10.0)]);
        let mut log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        gpus.poll(&log);
        pc.borrow_mut().cards[0].values = [None; SENSORS];
        gpus.poll(&log);
        for _ in 0..40 {
            pass(&mut log, 1);
            gpus.poll(&log);
        }
        // Once at the start, and then after 5, 10 and 20 seconds.
        assert_eq!((pc.borrow().opened, pc.borrow().closed), (4, 4));
        // The gap is in the recording all the same.
        assert_eq!(all(&log)[0].samples.len(), 42);
    }

    #[test]
    fn a_driver_that_only_knows_the_size_of_the_memory_does_not_answer() {
        let working = card("0000:01:00.0", "GPU-a", 10.0);
        let pc = pc(std::slice::from_ref(&working));
        let mut log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        gpus.poll(&log);

        // It is opened again after 5 seconds, which does not help yet.
        pc.borrow_mut().cards[0].values = only(&[MEMORY_TOTAL]);
        gpus.poll(&log);
        assert_eq!((pc.borrow().opened, pc.borrow().closed), (1, 1));
        pass(&mut log, 6);
        gpus.poll(&log);
        assert_eq!((pc.borrow().opened, pc.borrow().closed), (2, 2));

        pc.borrow_mut().cards = vec![working];
        pass(&mut log, 11);
        gpus.poll(&log);
        assert_eq!((pc.borrow().opened, pc.borrow().closed), (3, 2));

        let told = warnings(&log, true);
        assert_eq!(told.len(), 1);
        assert!(told[0].starts_with("GPU readings are missing for 1"));
        assert!(told[0].contains(&Cause::Failed.to_string()));
        // The size has the same gap as all the others, so the card does not look alive.
        let tracks = all(&log);
        assert_eq!(tracks.len(), SENSORS);
        for track in &tracks {
            let gaps: Vec<_> = values(track).iter().map(Option::is_none).collect();
            assert_eq!(gaps, [false, true, true, false], "{}", track.name);
        }
    }

    #[test]
    fn a_card_without_a_measured_value_leaves_the_other_one_alone() {
        let working = card("0000:01:00.0", "GPU-a", 10.0);
        let lost = Card {
            values: only(&[MEMORY_TOTAL, FAN_TARGET]),
            ..card("0000:41:00.0", "GPU-b", 0.0)
        };
        let pc = pc(&[lost, working]);
        let log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        gpus.poll(&log);
        gpus.poll(&log);
        assert_eq!((pc.borrow().opened, pc.borrow().closed), (1, 0));
        let tracks = all(&log);
        assert_eq!(tracks.len(), SENSORS);
        assert!(tracks.iter().all(|track| track.key.contains("0000:01:")));
    }

    #[test]
    fn a_card_that_never_told_anything_is_reported_but_not_looked_for() {
        let silent = Card {
            values: only(&[MEMORY_TOTAL, FAN_TARGET]),
            ..card("0000:41:00.0", "GPU-b", 0.0)
        };
        let pc = pc(&[card("0000:01:00.0", "GPU-a", 10.0), silent]);
        let mut log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        for _ in 0..30 {
            pass(&mut log, 1);
            gpus.poll(&log);
        }
        assert_eq!(pc.borrow().opened, 1);
        assert_eq!(
            warnings(&log, true),
            ["GPU1 readings are missing. Windows or a driver could not read them."]
        );
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn a_monitor_says_that_a_driver_does_not_answer_until_it_does() {
        let working = card("0000:01:00.0", "GPU-a", 10.0);
        let pc = pc(std::slice::from_ref(&working));
        let mut log = new_log();
        log.monitor_only = true;
        let mut gpus = open(&log, &pc).unwrap();
        gpus.poll(&log);
        assert!(log.status("GPU").is_empty());

        // One missing read is no trouble yet.
        pc.borrow_mut().cards[0].values = only(&[MEMORY_TOTAL, FAN_TARGET]);
        gpus.poll(&log);
        assert!(log.status("GPU").is_empty());
        for _ in 0..8 {
            pass(&mut log, 1);
            gpus.poll(&log);
        }
        let missing =
            ["GPU readings are missing at the moment. Windows or a driver could not read them."];
        assert_eq!(log.status("GPU"), missing);
        assert_eq!(log.status("GPU"), missing);

        pc.borrow_mut().cards = vec![working];
        pass(&mut log, 30);
        gpus.poll(&log);
        assert!(log.status("GPU").is_empty());
        // The end is about the whole time, although only the last read is left.
        assert_eq!(warnings(&log, true).len(), 1);
        let tracks = all(&log);
        assert_eq!(tracks.len(), SENSORS);
        assert!(tracks.iter().all(|track| track.samples.len() == 1));
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn a_monitor_says_which_one_of_two_cards_does_not_answer() {
        let pc = pc(&[
            card("0000:01:00.0", "GPU-a", 90.0),
            card("0000:41:00.0", "GPU-b", 5.0),
        ]);
        let mut log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        gpus.poll(&log);
        let lost = std::mem::replace(&mut pc.borrow_mut().cards[1].values, [None; SENSORS]);
        gpus.poll(&log);
        assert!(log.status("GPU").is_empty());
        for _ in 0..4 {
            pass(&mut log, 1);
            gpus.poll(&log);
        }
        assert_eq!(
            log.status("GPU"),
            ["GPU1 readings are missing at the moment. Windows or a driver could not read them."]
        );
        pc.borrow_mut().cards[1].values = lost;
        gpus.poll(&log);
        assert!(log.status("GPU").is_empty());
    }

    #[test]
    fn another_card_in_a_slot_does_not_continue_its_tracks() {
        let pc = pc(&[card("0000:01:00.0", "GPU-a", 10.0)]);
        let mut log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        gpus.poll(&log);
        pc.borrow_mut().cards[0].values = [None; SENSORS];
        gpus.poll(&log);

        pc.borrow_mut().cards = vec![card("0000:01:00.0", "GPU-c", 90.0)];
        pass(&mut log, 6);
        gpus.poll(&log);
        assert_eq!(
            loads(&all(&log)),
            [("0000:01:00.0", vec![Some(10.0), None, None])]
        );
    }

    #[test]
    fn a_pc_without_a_card_is_left_alone() {
        let pc = pc(&[]);
        let log = new_log();
        assert_eq!(open(&log, &pc).err(), Some(Refusal::NoCard));
        assert_eq!((pc.borrow().opened, pc.borrow().closed), (1, 1));
        let nothing = || Err::<Session, _>(Refusal::NotInstalled);
        let refusal = Gpus::open(&log, nothing).err();
        assert_eq!(refusal, Some(Refusal::NotInstalled));
        assert!(all(&log).is_empty());
    }

    #[test]
    fn windows_is_only_asked_if_no_card_answers_nvml() {
        let working = card("0000:41:00.0", "GPU-b", 20.0);
        let silent = Card {
            values: [None; SENSORS],
            ..card("0000:01:00.0", "GPU-a", 0.0)
        };
        // Neither the size of the memory nor the target of the fan says that a card works.
        let sized = Card {
            values: only(&[MEMORY_TOTAL]),
            ..silent.clone()
        };
        let lost = Card {
            values: only(&[MEMORY_TOTAL, FAN_TARGET]),
            ..silent.clone()
        };
        for (cards, refusal) in [
            (vec![working.clone()], None),
            (vec![silent.clone(), working], None),
            (vec![silent], Some(Refusal::Silent)),
            (vec![sized], Some(Refusal::Silent)),
            (vec![lost], Some(Refusal::Silent)),
            (vec![], Some(Refusal::NoCard)),
        ] {
            let pc = pc(&cards);
            let log = Log::new(Instant::now(), MIN_INTERVAL);
            let asked = Cell::new(false);
            let windows = || {
                asked.set(true);
                Some(super::adapters::one_gpu())
            };
            let mut gpus = open_gpus(&log, nvml(&pc), windows).unwrap();
            gpus.poll(&log);
            let asks_windows = refusal.is_some();
            assert_eq!(asked.get(), asks_windows);
            assert_eq!(log.state().health.refusal, refusal);

            // Everything is from the one source, and NVML does not stay open for nothing.
            let (keys, period, closed) = if asks_windows {
                ("/gpu-windows/", COUNTER_PERIOD, 1)
            } else {
                ("/gpu-nvidia/", MIN_INTERVAL, 0)
            };
            let tracks = all(&log);
            assert!(!tracks.is_empty());
            assert!(tracks.iter().all(|track| track.key.starts_with(keys)));
            assert_eq!(log.period(), period);
            assert_eq!((pc.borrow().opened, pc.borrow().closed), (1, closed));
        }

        let nothing = || None::<super::adapters::Windows>;
        let cause = open_gpus(&new_log(), nvml(&pc(&[])), nothing).err();
        assert_eq!(cause, Some(Cause::NoCounters));
    }

    #[test]
    fn a_card_that_nvml_only_lists_takes_no_number_from_the_others() {
        let silent = Card {
            values: [None; SENSORS],
            ..card("0000:01:00.0", "GPU-a", 0.0)
        };
        let log = new_log();
        let windows = || Some(super::adapters::one_gpu());
        let mut gpus = open_gpus(&log, nvml(&pc(&[silent])), windows).unwrap();
        gpus.poll(&log);
        assert_eq!(all(&log)[0].name, "GPU Dedicated Memory Used");
    }

    #[test]
    fn nobody_hears_about_nvml_without_an_nvidia_card_while_windows_stands_in() {
        for (refusal, is_fault) in [
            (Refusal::NotInstalled, false),
            (Refusal::NotRunning, false),
            (Refusal::NoCard, false),
            (Refusal::Redirected, true),
            (Refusal::Unusable, true),
            (Refusal::Failed(18), true),
            (Refusal::Silent, true),
        ] {
            let refused = move || Err::<Session, _>(refusal);
            let reason = refusal.to_string();

            let log = new_log();
            let windows = || Some(super::adapters::one_gpu());
            let mut gpus = open_gpus(&log, refused, windows).unwrap();
            gpus.poll(&log);
            assert!(!all(&log).is_empty());
            let told = warnings(&log, true);
            assert_eq!(told.len(), usize::from(is_fault), "{told:?}");
            assert!(told.iter().all(|warning| warning.starts_with(&reason)));

            // Without any GPU both reasons are of interest, and one warning has them.
            let log = new_log();
            let nothing = || None::<super::adapters::Windows>;
            let Err(cause) = open_gpus(&log, refused, nothing) else {
                panic!("there is no GPU to open");
            };
            let other_reason = cause.to_string();
            log.end(cause);
            let told = warnings(&log, false);
            assert_eq!(told.len(), 1, "{told:?}");
            assert!(told[0].contains(&reason) && told[0].contains(&other_reason));
        }
    }

    #[test]
    fn a_driver_that_stops_answering_is_one_warning_for_all_sensors() {
        let pc = pc(&[card("0000:01:00.0", "GPU-a", 10.0)]);
        let mut log = new_log();
        let mut gpus = open(&log, &pc).unwrap();
        gpus.poll(&log);
        pc.borrow_mut().cards[0].values = [None; SENSORS];
        for _ in 0..8 {
            pass(&mut log, 1);
            gpus.poll(&log);
        }
        let warnings = warnings(&log, true);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].starts_with("GPU readings are missing for "));
        assert!(warnings[0].contains(&Cause::Failed.to_string()));
        assert_eq!(all(&log).len(), SENSORS);
    }
}

mod adapters {
    use super::*;

    /// Names with a number each.
    type Values = Vec<(String, f64)>;

    const CARD: &str = "luid_0x00000000_0x0000D1A3_phys_0";

    /// What Windows answers to one read.
    #[derive(Default)]
    struct Read {
        /// For how many ms every engine had worked for a process. None is no answer.
        engines: Option<Values>,
        /// In GB.
        memory: Values,
    }

    /// An answer without a GPU.
    fn read() -> Read {
        Read {
            engines: Some(Values::new()),
            ..Default::default()
        }
    }

    impl Read {
        fn engine(mut self, process: u32, gpu: &str, engine: &str, busy_ms: f64) -> Self {
            let name = format!("pid_{process}_{gpu}_eng_{engine}");
            self.engines.get_or_insert_default().push((name, busy_ms));
            self
        }

        /// The first engine, which is one for 3D.
        fn graphics(self, process: u32, gpu: &str, busy_ms: f64) -> Self {
            self.engine(process, gpu, "0_engtype_3D", busy_ms)
        }

        fn memory(mut self, gpu: &str, gigabytes: f64) -> Self {
            self.memory.push((gpu.to_owned(), gigabytes));
            self
        }
    }

    /// The counters of a PC with an answer to every read. Before each one a second passes.
    pub(super) struct Windows {
        engines: VecDeque<Option<Values>>,
        memory: VecDeque<Values>,
        time_ms: f64,
        /// How long the next answers about the engines take in truth, 0 for all others.
        pauses_s: VecDeque<f64>,
        /// What Windows knows about the GPUs.
        gpus: Vec<Gpu>,
    }

    /// The graphics of a processor and two more cards beside [`CARD`]. Their LUIDs are in another
    /// order.
    const INTEGRATED: &str = "luid_0x00000000_0x00003333_phys_0";
    const RADEON: &str = "luid_0x00000000_0x00004444_phys_0";
    const GEFORCE: &str = "luid_0x00000000_0x00005555_phys_0";

    /// What Windows knows about these three.
    pub(super) fn known_gpus() -> Vec<Gpu> {
        let gpu = |luid, vendor, integrated, gigabytes: u64| Gpu {
            luid,
            vendor,
            integrated,
            memory: gigabytes << 30,
            ..Gpu::default()
        };
        vec![
            gpu(0x3333, 0x1002, true, 2),
            gpu(0x4444, 0x1002, false, 16),
            gpu(0x5555, 0x10de, false, 24),
        ]
    }

    impl Windows {
        fn new(reads: impl IntoIterator<Item = Read>) -> Self {
            let reads = reads.into_iter().map(|read| (read.engines, read.memory));
            let (engines, memory) = reads.unzip();
            Self {
                engines,
                memory,
                time_ms: 0.0,
                pauses_s: VecDeque::new(),
                gpus: known_gpus(),
            }
        }
    }

    impl Counters for Windows {
        /// The work and the time at which it was read, both in ms.
        type Busy = (f64, f64);

        fn engines(&mut self, mut each: impl FnMut(&str, Self::Busy)) -> bool {
            if let Some(pause_s) = self.pauses_s.pop_front() {
                thread::sleep(Duration::from_secs_f64(pause_s));
            }
            self.time_ms += 1000.0;
            let Some(engines) = self.engines.pop_front().flatten() else {
                return false;
            };
            for (name, busy_ms) in engines {
                each(&name, (busy_ms, self.time_ms));
            }
            true
        }

        fn percent(&self, before: Self::Busy, now: Self::Busy) -> Option<f64> {
            let (busy_ms, passed_ms) = (now.0 - before.0, now.1 - before.1);
            (busy_ms >= 0.0).then(|| 100.0 * busy_ms / passed_ms)
        }

        fn memory(&mut self, mut each: impl FnMut(&str, f64)) {
            for (name, gigabytes) in self.memory.pop_front().unwrap_or_default() {
                each(&name, gigabytes * GB);
            }
        }

        fn gpus(&self) -> Vec<Gpu> {
            self.gpus.clone()
        }
    }

    /// A PC with one GPU, which can be read once.
    pub(super) fn one_gpu() -> Windows {
        Windows::new([read().graphics(7, CARD, 0.0).memory(CARD, 1.0)])
    }

    /// A PC on which the Radeon renders. The GeForce and the processor only have work in between.
    pub(super) fn three_gpus() -> Windows {
        Windows::new([0.0, 1000.0, 2000.0, 3000.0].map(|ms| {
            read()
                .graphics(4, INTEGRATED, 0.05 * ms)
                .memory(INTEGRATED, 0.5)
                .graphics(7, RADEON, 0.97 * ms)
                .memory(RADEON, 12.0)
                .graphics(4, GEFORCE, 0.01 * ms)
                .memory(GEFORCE, 0.75)
        }))
    }

    /// Reads a PC as often as it has answers and returns everything that was logged.
    fn record(reads: impl IntoIterator<Item = Read>) -> Vec<SensorTrack> {
        let windows = Windows::new(reads);
        let count = windows.engines.len();
        let log = new_log();
        let mut gpus = Adapters::new(windows);
        for _ in 0..count {
            gpus.poll(&log);
        }
        all(&log)
    }

    #[test]
    fn the_tracks_say_what_windows_counts() {
        let work = |busy_ms, gigabytes| read().graphics(7, CARD, busy_ms).memory(CARD, gigabytes);
        let tracks = record([work(0.0, 8.0), work(970.0, 8.5)]);
        assert_eq!(
            tracks.iter().map(labels).collect::<Vec<_>>(),
            [
                [
                    "/gpu-windows/luid_0x00000000_0x0000d1a3_phys_0/load/0",
                    "GPU 3D Engine",
                    "Load",
                    "%"
                ],
                [
                    "/gpu-windows/luid_0x00000000_0x0000d1a3_phys_0/data/0",
                    "GPU Dedicated Memory Used",
                    "Data",
                    "GB"
                ],
            ]
        );
        // There is no load before the second read.
        assert_eq!(values(&tracks[0]), [Some(97.0)]);
        assert_eq!(values(&tracks[1]), [Some(8.0), Some(8.5)]);
        // The analysis has to know the load of a GPU by its name.
        assert!(crate::sensors::is_gpu_load(&tracks[0]));
        assert!(!crate::sensors::is_gpu_load(&tracks[1]));
    }

    #[test]
    fn a_load_is_between_two_reads_and_the_memory_at_its_own() {
        let work = |busy_ms| read().graphics(7, CARD, busy_ms).memory(CARD, 2.0);
        let no_engines = Read {
            engines: None,
            ..work(0.0)
        };
        let windows = Windows::new([work(0.0), work(500.0), no_engines, work(700.0)]);
        let mut log = new_log();
        let mut gpus = Adapters::new(windows);
        let mut reads = vec![poll(&mut gpus, &log)];
        for _ in 0..3 {
            pass(&mut log, 1);
            reads.push(poll(&mut gpus, &log));
        }

        let tracks = all(&log);
        assert_eq!(values(&tracks[0]), [Some(50.0), None, Some(10.0)]);
        let loads = times(&tracks[0]);
        assert_middle(loads[0], [&reads[0], &reads[1]]);
        assert_middle(loads[1], [&reads[1], &reads[2]]);
        // The engines did not answer in between, so this load is about the time of two reads.
        assert_middle(loads[2], [&reads[1], &reads[3]]);
        assert!(loads.is_sorted_by(|a, b| a < b));

        let memory = times(&tracks[1]);
        assert_eq!(memory.len(), reads.len());
        for (time_s, read) in memory.iter().zip(&reads) {
            assert!((read.start..=read.end).contains(time_s));
        }
    }

    #[test]
    fn no_load_begins_with_an_answer_that_took_too_long() {
        let work = |busy_ms| read().graphics(7, CARD, busy_ms).memory(CARD, 2.0);
        let mut windows = Windows::new([0.0, 500.0, 900.0, 1000.0, 1100.0].map(work));
        windows.pauses_s = VecDeque::from([0.0, 0.0, MAX_READ_S + 0.05]);
        let log = new_log();
        let mut gpus = Adapters::new(windows);
        for _ in 0..5 {
            gpus.poll(&log);
        }
        let tracks = all(&log);
        // The third answer is a gap, and the fourth one can only be the beginning of the fifth.
        assert_eq!(values(&tracks[0]), [Some(50.0), None, None, Some(10.0)]);
        assert!(times(&tracks[0]).is_sorted_by(|a, b| a < b));
        // The memory is a read of its own.
        assert_eq!(values(&tracks[1]), [Some(2.0); 5]);
    }

    #[test]
    fn a_pc_without_a_gpu_at_work_has_a_reason() {
        const SOFTWARE: &str = "luid_0x00000000_0x00001111_phys_0";
        let software: fn() -> Read = || read().graphics(4, SOFTWARE, 0.0).memory(SOFTWARE, 0.0);
        let no_answer: fn() -> Read = Read::default;
        for (answer, cause) in [(software, Cause::NoGpu), (no_answer, Cause::Failed)] {
            let mut log = new_log();
            let mut gpus = Adapters::new(Windows::new((0..6).map(|_| answer())));
            for _ in 0..6 {
                gpus.poll(&log);
                pass(&mut log, 1);
            }
            assert!(all(&log).is_empty());
            let warnings = warnings(&log, false);
            assert_eq!(warnings.len(), 1);
            assert!(warnings[0].contains(&cause.to_string()), "{warnings:?}");
        }
    }

    #[test]
    fn processes_share_an_engine_and_engines_are_never_added_up() {
        let work = |[game, desktop, second, compute, copy]: [f64; 5]| {
            read()
                .graphics(7, CARD, game)
                .graphics(8, CARD, desktop)
                .engine(7, CARD, "1_engtype_3D", second)
                .engine(7, CARD, "2_engtype_Compute", compute)
                .engine(7, CARD, "3_engtype_Copy", copy)
                .engine(7, CARD, "4_engtype_High Priority 3D", copy)
                .engine(7, CARD, "5_engtype_", copy)
        };
        let tracks = record([
            work([0.0; 5]),
            work([300.0, 450.0, 600.0, 900.0, 990.0]),
            work([400.0, 450.0, 1200.0, 1900.0, 1990.0]),
        ]);
        // 30 % and 45 % on one engine against 60 % on the other, then 10 % against 60 %.
        assert_eq!(values(&tracks[0]), [Some(75.0), Some(60.0)]);
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[1].name, "GPU Compute Engine");
        assert_eq!(values(&tracks[1]), [Some(90.0), Some(100.0)]);
        assert_eq!(tracks[2].name, "GPU Copy Engine");
        assert_eq!(values(&tracks[2]), [Some(99.0), Some(100.0)]);
    }

    #[test]
    fn engine_classes_have_independent_baselines_and_never_fill_in_for_graphics() {
        let work = |ms| {
            read()
                .graphics(7, CARD, ms)
                .engine(7, CARD, "1_engtype_Compute_0", 2.0 * ms)
                .engine(8, CARD, "1_engtype_Compute_0", ms)
                .engine(7, CARD, "2_engtype_Compute_1", 4.0 * ms)
                .engine(7, CARD, "3_engtype_VideoDecode", 5.0 * ms)
                .engine(7, CARD, "4_engtype_VideoProcessing", 6.0 * ms)
                .engine(7, CARD, "5_engtype_Compute_bad", ms)
        };
        let encode = |ms| work(ms).engine(7, CARD, "6_engtype_videoencode", ms);
        let tracks = record([
            encode(0.0),
            encode(100.0),
            work(200.0),
            encode(300.0),
            encode(300.0),
        ]);
        assert_eq!(tracks.len(), 5);
        for (track, (index, first)) in
            tracks
                .iter()
                .zip([(0, 10.), (1, 40.), (3, 50.), (4, 10.), (5, 60.)])
        {
            assert!(track.key.ends_with(&format!("/load/{index}")));
            assert_eq!(track.unit, "%");
            assert_eq!(crate::sensors::is_gpu_load(track), index == 0);
            assert_eq!(times(track), times(&tracks[0]));
            assert_eq!(values(track)[0], Some(first));
        }
        assert_eq!(values(&tracks[3]), [Some(10.), None, None, Some(0.)]);
        assert_eq!(
            values(&tracks[4]),
            [Some(60.), Some(60.), Some(60.), Some(0.)]
        );
    }

    #[test]
    fn the_engines_of_amd_have_spaces_and_numbers_in_their_names() {
        // As in oshi pull request 2114. What the last four do is in no track.
        let work = |ms| {
            [
                ("0_engtype_3D", ms),
                ("1_engtype_High Priority Compute", 2.0 * ms),
                ("2_engtype_Compute 0", ms),
                ("3_engtype_Compute 3", 3.0 * ms),
                ("4_engtype_Copy", 4.0 * ms),
                ("5_engtype_Video Decode 1", 5.0 * ms),
                ("6_engtype_Video Encode 0", 6.0 * ms),
                ("7_engtype_Video Codec 0", 7.0 * ms),
                ("8_engtype_High Priority 3D", 8.0 * ms),
                ("9_engtype_True Audio 1", 8.0 * ms),
                ("10_engtype_Timer 0", 8.0 * ms),
                ("11_engtype_Security 1", 8.0 * ms),
            ]
            .into_iter()
            .fold(read(), |read, (engine, ms)| {
                read.engine(7, CARD, engine, ms)
            })
        };
        let tracks = record([work(0.0), work(100.0)]);
        let found: Vec<_> = tracks
            .iter()
            .map(|track| {
                (
                    &*track.name,
                    &track.key[track.key.len() - 7..],
                    values(track),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("GPU 3D Engine", "/load/0", vec![Some(10.0)]),
                ("GPU Compute Engine", "/load/1", vec![Some(30.0)]),
                ("GPU Copy Engine", "/load/2", vec![Some(40.0)]),
                ("GPU Video Decode Engine", "/load/3", vec![Some(50.0)]),
                ("GPU Video Encode Engine", "/load/4", vec![Some(60.0)]),
                ("GPU Video Codec Engine", "/load/6", vec![Some(70.0)]),
            ]
        );
        // None of them passes for the load of the GPU.
        let loads = tracks
            .iter()
            .filter(|track| crate::sensors::is_gpu_load(track));
        assert_eq!(loads.count(), 1);
    }

    #[test]
    fn a_high_priority_queue_counts_as_a_compute_engine() {
        let work = |ms| {
            read()
                .graphics(7, CARD, 0.0)
                .engine(7, CARD, "1_engtype_High Priority Compute", 9.0 * ms)
                .engine(7, CARD, "2_engtype_Compute 0", ms)
                .memory(CARD, 1.0)
        };
        let tracks = record([work(0.0), work(100.0)]);
        assert_eq!(tracks[1].name, "GPU Compute Engine");
        assert_eq!(values(&tracks[1]), [Some(90.0)]);
    }

    #[test]
    fn cards_come_before_the_graphics_of_a_processor() {
        let log = new_log();
        let mut gpus = Adapters::new(three_gpus());
        for _ in 0..2 {
            gpus.poll(&log);
        }
        let mut loads = all(&log);
        loads.retain(|track| track.kind == "Load");
        let found: Vec<_> = loads
            .iter()
            .map(|track| (&*track.name, &*track.key, values(track)))
            .collect();
        assert_eq!(
            found,
            [
                (
                    "GPU 3D Engine",
                    "/gpu-windows/luid_0x00000000_0x00005555_phys_0/load/0",
                    vec![Some(1.0)]
                ),
                (
                    "GPU1 3D Engine",
                    "/gpu-windows/luid_0x00000000_0x00004444_phys_0/load/0",
                    vec![Some(97.0)]
                ),
                (
                    "GPU2 3D Engine",
                    "/gpu-windows/iluid_0x00000000_0x00003333_phys_0/load/0",
                    vec![Some(5.0)]
                ),
            ]
        );
    }

    #[test]
    fn beside_nvml_windows_only_reads_what_is_known_as_the_gpu_of_another_maker() {
        let log = new_log();
        // [`CARD`] has work too, but nobody knows whose it is.
        let mut windows = three_gpus();
        for (engines, busy_ms) in windows.engines.iter_mut().zip([0.0, 500.0]) {
            let name = format!("pid_7_{CARD}_eng_0_engtype_3D");
            engines.as_mut().unwrap().push((name, busy_ms));
        }
        let mut gpus = Adapters::beside_nvml(windows);
        for _ in 0..2 {
            gpus.poll(&log);
        }
        let tracks = all(&log);
        assert_eq!(tracks.len(), 4);
        assert!(tracks[..2].iter().all(|track| track.key.contains("4444")));
        assert!(tracks[2..].iter().all(|track| track.key.contains("3333")));
    }

    #[test]
    fn a_gpu_with_nothing_to_do_beside_nvml_is_no_trouble() {
        let idle = || read().graphics(4, INTEGRATED, 0.0).memory(INTEGRATED, 0.0);
        let mut log = new_log();
        let mut gpus = Adapters::beside_nvml(Windows::new((0..8).map(|_| idle())));
        for _ in 0..8 {
            gpus.poll(&log);
            pass(&mut log, 1);
        }
        assert!(all(&log).is_empty());
        assert!(warnings(&log, false).is_empty());
    }

    #[test]
    fn a_gpu_that_is_gone_is_reported_by_its_number() {
        let radeon = |ms| read().graphics(7, RADEON, ms).memory(RADEON, 12.0);
        // No program uses the other one for a while, and then its driver is gone.
        let both = |ms: f64| {
            radeon(ms)
                .graphics(4, INTEGRATED, ms)
                .memory(INTEGRATED, 0.5)
        };
        let unused = |ms: f64| radeon(ms).memory(INTEGRATED, 0.0);
        let reads = [both(0.0), both(100.0)]
            .into_iter()
            .chain((2..8).map(|second| unused(100.0 * f64::from(second))))
            .chain((8..14).map(|second| radeon(100.0 * f64::from(second))));
        let mut log = new_log();
        let mut gpus = Adapters::new(Windows::new(reads));
        for _ in 0..14 {
            gpus.poll(&log);
            pass(&mut log, 1);
        }
        let told = warnings(&log, true);
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].starts_with("GPU1 readings are missing for 6 s. "));
    }

    #[test]
    fn integrated_graphics_can_decode_video_with_idle_3d_and_no_dedicated_memory() {
        let work = |ms| {
            read()
                .graphics(2, CARD, 0.)
                .engine(2, CARD, "1_engtype_VideoDecode", ms)
                .memory(CARD, 0.)
        };
        let tracks = record([work(0.), work(800.)]);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].name, "GPU 3D Engine");
        assert_eq!(values(&tracks[0]), [Some(0.)]);
        assert_eq!(tracks[1].name, "GPU Video Decode Engine");
        assert_eq!(values(&tracks[1]), [Some(80.)]);
    }

    #[test]
    fn gpus_and_linked_cards_are_kept_apart() {
        let work = |[first, linked, other]: [f64; 3]| {
            read()
                .graphics(7, "luid_0x00000001_0x0000D1A3_phys_0", other)
                .graphics(7, "luid_0x00000000_0x0000D1A3_phys_1", linked)
                .graphics(7, "luid_0x00000000_0x0000D1A3_phys_0", first)
        };
        let tracks = record([work([0.0; 3]), work([300.0, 200.0, 100.0])]);
        let loads: Vec<_> = tracks
            .iter()
            .map(|track| (&*track.name, values(track)))
            .collect();
        assert_eq!(
            loads,
            [
                ("GPU 3D Engine", vec![Some(30.0)]),
                ("GPU1 3D Engine", vec![Some(20.0)]),
                ("GPU2 3D Engine", vec![Some(10.0)]),
            ]
        );
    }

    #[test]
    fn software_and_neural_processors_are_no_gpus() {
        // Their LUIDs are lower than that of the card, which is the first GPU all the same.
        const SOFTWARE: &str = "luid_0x00000000_0x00001111_phys_0";
        const NEURAL: &str = "luid_0x00000000_0x00002222_phys_0";
        let work = |busy_ms| {
            read()
                .graphics(4, SOFTWARE, 0.0)
                .engine(4, SOFTWARE, "1_engtype_3D", 0.0)
                .memory(SOFTWARE, 0.0)
                .engine(9, NEURAL, "0_engtype_Compute", busy_ms)
                .memory(NEURAL, 2.0)
                .graphics(7, CARD, busy_ms)
                .memory(CARD, 4.0)
        };
        let tracks = record([0.0, 500.0, 1000.0].map(work));
        assert_eq!(tracks.len(), 2);
        assert!(tracks.iter().all(|track| track.key.contains("0x0000d1a3")));
        assert_eq!(tracks[0].name, "GPU 3D Engine");
        assert_eq!(values(&tracks[0]), [Some(50.0), Some(50.0)]);
    }

    #[test]
    fn a_gpu_without_memory_of_its_own_only_has_a_load() {
        let work = |busy_ms, gigabytes| read().graphics(7, CARD, busy_ms).memory(CARD, gigabytes);
        // Until it works, nobody can tell it from the software renderer.
        let tracks = record([
            work(0.0, 0.0),
            work(0.0, 0.0),
            work(200.0, 0.0),
            work(200.0, 0.0),
        ]);
        assert_eq!(tracks.len(), 1);
        assert_eq!(values(&tracks[0]), [Some(20.0), Some(0.0)]);

        // Where there was some in use, none is a reading.
        let tracks = record([work(0.0, 0.5), work(0.0, 0.0), work(0.0, 0.25)]);
        assert_eq!(values(&tracks[0]), [Some(0.0), Some(0.0)]);
        assert_eq!(values(&tracks[1]), [Some(0.5), Some(0.0), Some(0.25)]);
    }

    #[test]
    fn a_process_counts_from_its_second_read_on() {
        let tracks = record([
            read().graphics(7, CARD, 5000.0),
            // Another one starts.
            read().graphics(7, CARD, 5100.0).graphics(8, CARD, 900.0),
            read().graphics(7, CARD, 5200.0).graphics(8, CARD, 1200.0),
            // It ends.
            read().graphics(7, CARD, 5300.0),
            // So does the first one, whose number a new process gets.
            read().graphics(7, CARD, 50.0),
            read().graphics(7, CARD, 150.0),
        ]);
        assert_eq!(tracks.len(), 1);
        assert_eq!(
            values(&tracks[0]),
            [Some(10.0), Some(40.0), Some(10.0), None, Some(10.0)]
        );
    }

    #[test]
    fn a_counter_that_fails_leaves_a_gap_in_its_own_track_only() {
        let work = |busy_ms| read().graphics(7, CARD, busy_ms).memory(CARD, 2.0);
        let no_engines = Read {
            engines: None,
            ..work(0.0)
        };
        let no_memory = Read {
            memory: Values::new(),
            ..work(1000.0)
        };
        let tracks = record([
            work(0.0),
            work(500.0),
            no_engines,
            // 200 ms of work in the two seconds since the last answer.
            work(700.0),
            no_memory,
            Read::default(),
        ]);
        assert_eq!(
            values(&tracks[0]),
            [Some(50.0), None, Some(10.0), Some(30.0), None]
        );
        let used = Some(2.0);
        assert_eq!(values(&tracks[1]), [used, used, used, used, None, None]);
    }

    #[test]
    fn the_memory_is_enough_if_windows_knows_no_engines() {
        let work = || Read {
            engines: None,
            ..read()
                .memory("luid_0x00000000_0x00001111_phys_0", 0.0)
                .memory(CARD, 2.0)
        };
        let tracks = record([work(), work()]);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].name, "GPU Dedicated Memory Used");
        assert_eq!(values(&tracks[0]), [Some(2.0), Some(2.0)]);
    }

    #[test]
    fn a_pc_that_slept_was_not_idle() {
        let work = |busy_ms| read().graphics(7, CARD, busy_ms);
        let windows = Windows::new([0.0, 800.0, 810.0, 1610.0].map(work));
        let mut log = new_log();
        let mut gpus = Adapters::new(windows);
        gpus.poll(&log);
        gpus.poll(&log);
        pass(&mut log, 10);
        gpus.poll(&log);
        gpus.poll(&log);
        assert_eq!(values(&all(&log)[0]), [Some(80.0), None, Some(80.0)]);
    }

    #[test]
    fn a_load_is_never_above_all_of_the_time() {
        let work =
            |[game, desktop]: [f64; 2]| read().graphics(7, CARD, game).graphics(8, CARD, desktop);
        let tracks = record([
            work([0.0, 0.0]),
            work([700.0, 304.0]),
            work([950.0, f64::INFINITY]),
        ]);
        assert_eq!(values(&tracks[0]), [Some(100.0), Some(25.0)]);
    }

    #[test]
    fn the_letters_of_a_name_can_have_either_case() {
        let work = |busy_ms| Read {
            engines: Some(vec![(
                "PID_7_LUID_0X0000000A_0X0000D1A3_PHYS_0_ENG_0_ENGTYPE_3d".to_owned(),
                busy_ms,
            )]),
            memory: vec![("luid_0x0000000a_0x0000d1a3_phys_0".to_owned(), 1.0)],
        };
        let tracks = record([0.0, 500.0].map(work));
        assert_eq!(tracks.len(), 2);
        let gpu = "/gpu-windows/luid_0x0000000a_0x0000d1a3_phys_0/";
        assert!(tracks.iter().all(|track| track.key.starts_with(gpu)));
    }

    #[test]
    fn a_name_that_is_built_differently_is_nobodys() {
        const ENGINES: [&str; 11] = [
            "",
            "_Total",
            "pid_7",
            "pid_7_luid_0x00000000_0x0000D1A3_phys_0",
            "pid_7_luid_0x00000000_0x0000D1A3_phys_0_eng_0",
            "pid_7_luid_0x00000000_0x0000D1A3_phys_0_eng__engtype_3D",
            "pid_7_luid_0x00000000_0x0000D1A3_eng_0_engtype_3D",
            "luid_0x00000000_0x0000D1A3_phys_0_eng_0_engtype_3D",
            "pid_7_luid_0x100000000_0x0000D1A3_phys_0_eng_0_engtype_3D",
            "pid_99999999999_luid_0x00000000_0x0000D1A3_phys_0_eng_0_engtype_3D",
            "píd_7_luid_0x00000000_0x0000D1A3_phys_0_eng_0_engtype_3D",
        ];
        const MEMORY: [&str; 5] = [
            "",
            "_Total",
            "luid_0x00000000_0x0000D1A3",
            "luid_0x00000000_0x0000D1A3_phys_",
            "luid_0x00000000_0x0000D1A3_phys_0_part_0",
        ];
        let work = |busy_ms| Read {
            engines: Some(ENGINES.map(|name| (name.to_owned(), busy_ms)).into()),
            memory: MEMORY.map(|name| (name.to_owned(), 1.0)).into(),
        };
        assert!(record([0.0, 500.0].map(work)).is_empty());
        // Also if there is nothing to tell that the memory is that of a GPU.
        let no_engines = Read {
            engines: None,
            ..work(0.0)
        };
        assert!(record([no_engines]).is_empty());
    }

    #[test]
    fn a_driver_that_starts_again_brings_another_gpu_up_to_a_limit() {
        let work = |luid: u32| {
            let gpu = format!("luid_0x00000000_0x{luid:08X}_phys_0");
            read().graphics(7, &gpu, 0.0).memory(&gpu, 1.0)
        };
        let tracks = record((1..=40).map(work));
        assert_eq!(tracks.len(), 32);
        assert_eq!(tracks[1].name, "GPU1 Dedicated Memory Used");
        // The first one is gone since the second read and does not keep its last value.
        assert_eq!(values(&tracks[0])[..3], [Some(1.0), None, None]);
    }
}

mod health {
    use super::*;

    /// How long a source may be silent in these tests.
    const LIMIT_S: f64 = 3.0;

    /// A source that has answered at second 1.
    fn healthy() -> Health {
        let mut health = Health::new();
        health.answer(1.0, LIMIT_S);
        health
    }

    /// What the user hears about a source with readings if the recording ends at `end_s`.
    fn told(mut health: Health, end_s: f64) -> Vec<String> {
        health.finish(end_s, LIMIT_S, false);
        health.warnings("GPU", true)
    }

    #[test]
    fn a_source_that_answers_leaves_no_word() {
        let mut health = healthy();
        for second in 2..100 {
            let now_s = f64::from(second);
            health.ask(now_s);
            // An average is about the time before it was asked for.
            health.answer(now_s - 1.0, LIMIT_S);
        }
        // Nobody asks it for a while.
        assert!(told(health, 1000.0).is_empty());
    }

    #[test]
    fn a_short_silence_is_no_outage() {
        let mut health = healthy();
        for second in [10.0, 20.0, 30.0] {
            health.ask(second);
            health.blame(Cause::Failed);
            health.ask(second + 1.0);
            health.answer(second + LIMIT_S, LIMIT_S);
        }
        health.ask(99.0);
        assert!(told(health, 100.0).is_empty());
    }

    #[test]
    fn a_source_has_one_warning_for_all_outages() {
        let mut health = healthy();
        health.ask(10.0);
        health.blame(Cause::Failed);
        health.ask(11.0);
        health.answer(20.0, LIMIT_S);
        health.ask(30.0);
        health.blame(Cause::Late);
        health.answer(35.4, LIMIT_S);
        assert_eq!(
            told(health, 60.0),
            ["GPU readings are missing for 15 s. Windows or a driver took too long to read them."]
        );

        // This one lasts until the end.
        let mut health = healthy();
        health.ask(10.0);
        health.blame(Cause::Failed);
        assert_eq!(
            told(health, 60.0),
            ["GPU readings are missing for 50 s. Windows or a driver could not read them."]
        );
    }

    #[test]
    fn a_source_that_does_not_come_back_has_no_other_reason() {
        let mut health = healthy();
        health.ask(10.0);
        health.blame(Cause::Failed);
        health.finish(60.0, LIMIT_S, true);
        let warnings = health.warnings("GPU", true);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains(&Cause::NoAnswer.to_string()));

        // A thread that only hangs while it closes its source has read everything.
        let mut health = healthy();
        health.finish(60.0, LIMIT_S, true);
        assert!(health.warnings("GPU", true).is_empty());
    }

    #[test]
    fn a_source_without_readings_is_missing_unless_the_recording_was_short() {
        for (end_s, count) in [(2.0, 0), (60.0, 1)] {
            let mut health = Health::new();
            health.finish(end_s, LIMIT_S, true);
            let warnings = health.warnings("CPU", false);
            assert_eq!(warnings.len(), count);
            let start = "CPU readings are missing. ";
            assert!(warnings.iter().all(|text| text.starts_with(start)));
        }

        // One that is gone cannot answer later, so this is certain at once.
        let mut health = Health::new();
        health.end(Cause::NoCounters);
        health.finish(0.1, LIMIT_S, false);
        assert_eq!(health.warnings("CPU", false).len(), 1);
    }

    #[test]
    fn a_reason_is_a_sentence_without_its_period() {
        let causes = [
            Cause::NoAnswer,
            Cause::Failed,
            Cause::Late,
            Cause::StandsStill,
            Cause::NoCounters,
            Cause::NoGpu,
            Cause::Crashed,
        ];
        let refusals = [
            Refusal::NotInstalled,
            Refusal::NotRunning,
            Refusal::NoCard,
            Refusal::Redirected,
            Refusal::Unusable,
            Refusal::Failed(18),
            Refusal::Silent,
        ];
        let causes = causes.iter().map(Cause::to_string);
        for text in causes.chain(refusals.iter().map(Refusal::to_string)) {
            assert!(text.starts_with(char::is_uppercase), "{text}");
            assert!(!text.ends_with('.'), "{text}");
        }
    }

    /// What the user hears at `now_s` about a source with readings while the recording goes on.
    #[cfg(feature = "desktop")]
    fn status(health: &Health, now_s: f64) -> Vec<String> {
        health.status("GPU", true, now_s, LIMIT_S)
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn the_status_has_an_outage_for_as_long_as_it_lasts() {
        let mut health = healthy();
        assert!(status(&health, 10.0).is_empty());
        health.ask(10.0);
        health.blame(Cause::Failed);
        assert!(status(&health, 10.0 + LIMIT_S).is_empty());
        // The text does not count the seconds, so it stays the same.
        let missing =
            ["GPU readings are missing at the moment. Windows or a driver could not read them."];
        for now_s in [14.0, 40.0] {
            assert_eq!(status(&health, now_s), missing);
        }
        health.answer(40.0, LIMIT_S);
        assert!(status(&health, 41.0).is_empty());
        // The end is still about it.
        assert_eq!(
            told(health, 60.0),
            ["GPU readings are missing for 30 s. Windows or a driver could not read them."]
        );
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn the_status_says_at_once_what_is_gone_for_good() {
        // Windows has taken over from the driver of the card, but only for the load and the memory.
        let mut health = healthy();
        health.refusal = Some(Refusal::Unusable);
        let nvml = health.warnings("GPU", true);
        assert_eq!(nvml.len(), 1);
        assert_eq!(status(&health, 1.5), nvml);

        // The end cannot say anything else, whether there were readings or not.
        health.end(Cause::Crashed);
        for (has_readings, count) in [(true, 2), (false, 1)] {
            let gone = health.status("GPU", has_readings, 1.5, LIMIT_S);
            assert_eq!(gone.len(), count);
            assert!(gone[count - 1].contains(&Cause::Crashed.to_string()));
            assert_eq!(gone, health.warnings("GPU", has_readings));
        }
    }
}

mod recorder {
    use super::*;

    /// Makes a source of a function that is called for every poll.
    struct Poll<F>(F);

    impl<F: FnMut(&Log)> Source for Poll<F> {
        fn poll(&mut self, log: &Log) {
            (self.0)(log);
        }
    }

    const QUICK: Duration = Duration::from_millis(5);

    /// Adds a source that counts its reads.
    fn count(recorder: &mut Recorder, name: &'static str, period: Duration) {
        let open = move |log: &Log| {
            let place = log.add(load(name));
            let mut reads = 0.0;
            Ok(Poll(move |log: &Log| {
                reads += 1.0;
                log.record(place, || [Some(reads)]);
            }))
        };
        recorder.add(name, period, open).unwrap();
    }

    /// The last value of a sensor.
    fn last(recorder: &Recorder, name: &str) -> Option<f64> {
        let latest = recorder.latest();
        let track = latest.iter().find(|track| track.name == name)?;
        assert_eq!(track.samples.len(), 1);
        track.samples[0].value
    }

    fn wait_for(mut happened: impl FnMut() -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !happened() {
            assert!(Instant::now() < deadline, "It never happened");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Records the GPUs of a PC on which NVML finds these cards, until `happened` finds what it
    /// waits for in the latest readings.
    fn record_gpus(
        cards: Result<Vec<super::gpu::Card>, Refusal>,
        list: Vec<Gpu>,
        happened: impl Fn(&[SensorTrack]) -> bool,
    ) -> (Vec<SensorTrack>, Vec<String>) {
        let mut recorder = Recorder::new();
        let nvml = move || cards.clone().map(super::gpu::session);
        let windows = || Some(super::adapters::three_gpus());
        recorder
            .add_gpus(MIN_INTERVAL, nvml, windows, move || list.clone())
            .unwrap();
        wait_for(|| happened(&recorder.latest()));
        recorder.finish_with_warnings()
    }

    /// How many readings have a key that begins so.
    fn count_keys(tracks: &[SensorTrack], start: &str) -> usize {
        tracks
            .iter()
            .filter(|track| track.key.starts_with(start))
            .count()
    }

    #[test]
    fn a_geforce_and_the_gpus_beside_it_are_all_read_and_numbered() {
        let geforce = super::gpu::card("0000:01:00.0", "GPU-a", 1.0);
        let gpus = super::adapters::known_gpus();
        let (tracks, warnings) = record_gpus(Ok(vec![geforce]), gpus, |latest| {
            count_keys(latest, "/gpu-nvidia/") > 0 && count_keys(latest, "/gpu-windows/") > 1
        });
        assert!(warnings.is_empty(), "{warnings:?}");
        let name = |key: &str| {
            let track = tracks.iter().find(|track| track.key == key);
            track.map(|track| &*track.name)
        };
        assert_eq!(name("/gpu-nvidia/0000:01:00.0/load/0"), Some("GPU Core"));
        for (key, expected) in [
            (
                "luid_0x00000000_0x00004444",
                Some("GPU1 Dedicated Memory Used"),
            ),
            (
                "iluid_0x00000000_0x00003333",
                Some("GPU2 Dedicated Memory Used"),
            ),
            // NVML has read this one already.
            ("luid_0x00000000_0x00005555", None),
        ] {
            assert_eq!(name(&format!("/gpu-windows/{key}_phys_0/data/0")), expected);
        }
    }

    #[test]
    fn without_another_gpu_or_without_nvml_there_is_nothing_more_to_read() {
        let geforce = super::gpu::card("0000:01:00.0", "GPU-a", 97.0);
        let only_nvidia = super::adapters::known_gpus().split_off(2);
        for (cards, list, source) in [
            (Ok(vec![geforce]), only_nvidia, "/gpu-nvidia/"),
            // All GPUs are read by the one that stands in.
            (
                Err(Refusal::NotInstalled),
                super::adapters::known_gpus(),
                "/gpu-windows/",
            ),
        ] {
            let mut recorder = Recorder::new();
            let nvml = move || cards.clone().map(super::gpu::session);
            let windows = || Some(super::adapters::three_gpus());
            recorder
                .add_gpus(MIN_INTERVAL, nvml, windows, move || list.clone())
                .unwrap();
            wait_for(|| recorder.workers[1].thread.is_finished());
            wait_for(|| !recorder.latest().is_empty());
            // Nobody hears about the other source, however long the recording takes.
            let other = &recorder.workers[1];
            other.log.state().health.finish(1000.0, 1.0, false);
            let (tracks, warnings) = recorder.finish_with_warnings();
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(count_keys(&tracks, source), tracks.len());
            assert!(tracks.iter().any(|track| track.name.starts_with("GPU ")));
        }
    }

    #[test]
    fn the_other_gpus_have_a_word_of_their_own_if_windows_cannot_count_them() {
        let mut recorder = Recorder::new();
        let cards = vec![super::gpu::card("0000:01:00.0", "GPU-a", 97.0)];
        let nvml = move || Ok(super::gpu::session(cards.clone()));
        let windows = || None::<super::adapters::Windows>;
        recorder
            .add_gpus(MIN_INTERVAL, nvml, windows, super::adapters::known_gpus)
            .unwrap();
        wait_for(|| recorder.workers[1].thread.is_finished());
        let (_, warnings) = recorder.finish_with_warnings();
        assert_eq!(
            warnings,
            [
                "Other GPU readings are missing. Windows has no working performance counter for them."
            ]
        );
    }

    #[test]
    fn a_recording_has_every_reading_in_its_order_and_no_warning() {
        let mut recorder = Recorder::new();
        count(&mut recorder, "a", QUICK);
        wait_for(|| last(&recorder, "a") >= Some(3.0));
        let (tracks, warnings) = recorder.finish_with_warnings();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(tracks.len(), 1);
        let samples = &tracks[0].samples;
        assert!(samples.len() >= 3);
        assert!(samples[0].time_s >= 0.0);
        assert!(samples.is_sorted_by(|a, b| a.time_s < b.time_s));
        for (sample, read) in samples.iter().zip(1_u32..) {
            assert_eq!(sample.value, Some(f64::from(read)));
        }
    }

    #[test]
    fn a_source_that_hangs_holds_up_nothing_else() {
        let (release, released) = mpsc::channel::<()>();
        let (is_open, closed) = mpsc::channel::<()>();
        let mut recorder = Recorder::new();
        let open = move |log: &Log| {
            let place = log.add(load("hangs"));
            let mut is_first = true;
            Ok(Poll(move |log: &Log| {
                // Dropped with the source.
                let _is_open = &is_open;
                log.record(place, || {
                    if !std::mem::take(&mut is_first) {
                        // Nothing is ever sent, so this waits until the other end is dropped.
                        let _ = released.recv();
                    }
                    [Some(1.0)]
                });
            }))
        };
        recorder.add("hangs", QUICK, open).unwrap();
        count(&mut recorder, "works", QUICK);
        wait_for(|| last(&recorder, "hangs").is_some());
        wait_for(|| last(&recorder, "works") >= Some(3.0));

        let began = Instant::now();
        let tracks = recorder.finish();
        assert!(began.elapsed() < SHUTDOWN_LIMIT + PATIENCE / 2);
        assert_eq!(tracks.len(), 2);
        assert_eq!(values(&tracks[0]), [Some(1.0)]);
        assert!(tracks[1].samples.len() >= 3);

        // Its thread was not given up: it closes the source as soon as the driver answers.
        assert_eq!(closed.try_recv(), Err(mpsc::TryRecvError::Empty));
        drop(release);
        assert_eq!(
            closed.recv_timeout(PATIENCE),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_source_that_this_pc_does_not_have_leaves_a_reason_and_no_track() {
        let mut recorder = Recorder::new();
        let open = |_: &Log| Err::<Poll<fn(&Log)>, _>(Cause::NoCounters);
        recorder.add("CPU", QUICK, open).unwrap();
        count(&mut recorder, "a", QUICK);
        wait_for(|| recorder.workers[0].thread.is_finished());
        wait_for(|| last(&recorder, "a").is_some());
        let (tracks, warnings) = recorder.finish_with_warnings();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].name, "a");
        assert_eq!(
            warnings,
            ["CPU readings are missing. Windows has no working performance counter for them."]
        );
    }

    #[test]
    fn a_source_that_never_answers_is_a_warning_and_no_delay() {
        let (release, released) = mpsc::channel::<()>();
        let mut recorder = Recorder::new();
        count(&mut recorder, "a", QUICK);
        // The recording of this source began half a minute ago.
        recorder.origin -= Duration::from_secs(30);
        let open = move |_: &Log| {
            let _ = released.recv();
            Err::<Poll<fn(&Log)>, _>(Cause::NoCounters)
        };
        recorder.add("GPU", QUICK, open).unwrap();
        wait_for(|| last(&recorder, "a").is_some());

        let began = Instant::now();
        let (tracks, warnings) = recorder.finish_with_warnings();
        assert!(began.elapsed() < SHUTDOWN_LIMIT + PATIENCE / 2);
        assert_eq!(tracks.len(), 1);
        assert_eq!(
            warnings,
            ["GPU readings are missing. Windows or a driver did not answer."]
        );
        drop(release);
    }

    #[test]
    fn a_source_that_opens_late_lacks_the_beginning() {
        let mut recorder = Recorder::new();
        recorder.origin -= Duration::from_secs(10);
        count(&mut recorder, "GPU", QUICK);
        wait_for(|| last(&recorder, "GPU").is_some());
        let (tracks, warnings) = recorder.finish_with_warnings();
        assert_eq!(tracks.len(), 1);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].starts_with("GPU readings are missing for 1"));
        assert!(warnings[0].contains(&Cause::NoAnswer.to_string()));
    }

    #[test]
    fn a_panic_ends_one_source_and_keeps_what_it_has_read() {
        let mut recorder = Recorder::new();
        let open = |log: &Log| {
            let place = log.add(load("b"));
            let mut reads = 0.0;
            Ok(Poll(move |log: &Log| {
                assert!(reads < 2.0, r"C:\Users\Somebody\driver.log is missing");
                reads += 1.0;
                log.record(place, || [Some(reads)]);
            }))
        };
        recorder.add("GPU", QUICK, open).unwrap();
        count(&mut recorder, "a", QUICK);
        wait_for(|| recorder.workers[0].thread.is_finished());
        wait_for(|| last(&recorder, "a") >= Some(3.0));
        // What the panic said can have a path or a name in it, so it is not repeated.
        let stopped =
            ["GPU readings stopped early. Reading them hit an unexpected error in this program."];
        #[cfg(feature = "desktop")]
        {
            assert_eq!(recorder.status(), stopped);
        }
        let (tracks, warnings) = recorder.finish_with_warnings();
        assert_eq!(warnings, stopped);
        assert_eq!(tracks.len(), 2);
        assert_eq!(values(&tracks[0]), [Some(1.0), Some(2.0)]);
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn the_status_of_a_monitor_changes_nothing_about_its_end() {
        let (release, released) = mpsc::channel::<()>();
        let mut recorder = Recorder::new();
        recorder.monitor_only = true;
        count(&mut recorder, "RAM", QUICK);
        // The other two began half a minute ago.
        recorder.origin -= Duration::from_secs(30);
        let open = |_: &Log| Err::<Poll<fn(&Log)>, _>(Cause::NoCounters);
        recorder.add("CPU", QUICK, open).unwrap();
        let open = move |_: &Log| {
            let _ = released.recv();
            Err::<Poll<fn(&Log)>, _>(Cause::NoCounters)
        };
        recorder.add("GPU", QUICK, open).unwrap();
        wait_for(|| recorder.workers[1].thread.is_finished());
        wait_for(|| last(&recorder, "RAM") >= Some(3.0));

        // Nobody waits for the one that hangs.
        let missing = [
            "CPU readings are missing. Windows has no working performance counter for them.",
            "GPU readings are missing. Windows or a driver did not answer.",
        ];
        for _ in 0..3 {
            assert_eq!(recorder.status(), missing);
        }
        let (tracks, warnings) = recorder.finish_with_warnings();
        assert_eq!(warnings, missing);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].samples.len(), 1);
        drop(release);
    }

    #[test]
    fn a_recording_that_is_too_long_says_so_once() {
        const NAMES: [&str; 2] = ["RAM", "GPU"];
        let mut recorder = Recorder::new();
        for name in NAMES {
            let open = move |log: &Log| {
                let place = log.add(load(name));
                fill_up(log, place);
                Ok(Poll(move |log: &Log| {
                    log.record(place, || [Some(2.0)]);
                }))
            };
            recorder.add(name, QUICK, open).unwrap();
        }
        wait_for(|| NAMES.map(|name| last(&recorder, name)) == [Some(2.0); 2]);
        let (tracks, warnings) = recorder.finish_with_warnings();
        assert_eq!(tracks.len(), 2);
        assert_eq!(warnings.len(), 1);
        // A quarter of the samples, which were a second apart.
        assert!(warnings[0].contains(" first 18.2 hours "));
    }

    #[test]
    fn a_dropped_recorder_wakes_and_ends_its_threads() {
        let (is_open, closed) = mpsc::channel::<()>();
        let mut recorder = Recorder::new();
        let open = move |log: &Log| {
            let place = log.add(load("a"));
            Ok(Poll(move |log: &Log| {
                let _is_open = &is_open;
                log.record(place, || [Some(1.0)]);
            }))
        };
        // It sleeps for much longer than this test lasts.
        recorder.add("a", 100 * PATIENCE, open).unwrap();
        wait_for(|| last(&recorder, "a").is_some());
        drop(recorder);
        assert_eq!(
            closed.recv_timeout(PATIENCE),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_recorder_has_settled_once_every_source_was_read_twice_or_is_gone() {
        let (release, released) = mpsc::channel::<()>();
        let mut recorder = Recorder::new();
        count(&mut recorder, "a", QUICK);
        let open = |_: &Log| Err::<Poll<fn(&Log)>, _>(Cause::NoCounters);
        recorder.add("CPU", QUICK, open).unwrap();
        wait_for(|| recorder.is_settled());
        assert!(last(&recorder, "a") >= Some(2.0));

        // Windows can take long to open a counter.
        let open = move |log: &Log| {
            let _ = released.recv();
            let place = log.add(load("GPU"));
            Ok(Poll(move |log: &Log| {
                log.record(place, || [Some(1.0)]);
            }))
        };
        recorder.add("GPU", QUICK, open).unwrap();
        wait_for(|| last(&recorder, "a") >= Some(5.0));
        assert!(!recorder.is_settled());
        drop(release);
        wait_for(|| recorder.is_settled());
        assert!(last(&recorder, "GPU").is_some());
    }
}

#[cfg(feature = "hud")]
mod hud_adapter {
    use super::*;

    /// Two GPUs in use. The idle one has the lower LUID. Every read is a second after the last.
    struct TwoGpus(f64);

    impl Counters for TwoGpus {
        /// The work and the time of the read, both in ms.
        type Busy = (f64, f64);

        fn engines(&mut self, mut each: impl FnMut(&str, Self::Busy)) -> bool {
            self.0 += 1000.0;
            let time_ms = self.0;
            each(
                "pid_4_luid_0x00000000_0x0000C001_phys_0_eng_0_engtype_3D",
                (0.25 * time_ms, time_ms),
            );
            each(
                "pid_7_luid_0x00000000_0x0000D1A3_phys_0_eng_0_engtype_3D",
                (0.75 * time_ms, time_ms),
            );
            true
        }

        fn percent(&self, before: Self::Busy, now: Self::Busy) -> Option<f64> {
            Some(100.0 * (now.0 - before.0) / (now.1 - before.1))
        }

        fn memory(&mut self, mut each: impl FnMut(&str, f64)) {
            each("luid_0x00000000_0x0000C001_phys_0", 0.5 * GB);
            each("luid_0x00000000_0x0000D1A3_phys_0", 9.0 * GB);
        }
    }

    #[test]
    fn the_hud_shows_the_gpu_that_works_although_the_first_read_has_no_loads() {
        let log = new_log();
        let mut gpus = Adapters::new(TwoGpus(0.0));
        let mut preferred = None;
        let mut shown = Vec::new();
        for _ in 0..4 {
            gpus.poll(&log);
            // The desktop looks every 150 ms, so also between the first and the second read.
            let out = crate::overlay::Readout::live(None, &log.latest(), 1.0, true, &mut preferred);
            shown.push((out.gpu_pct, out.vram_gb));
        }
        assert_eq!(shown[1..], [(Some(75.0), Some(9.0)); 3]);
    }
}
