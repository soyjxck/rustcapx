//! Recordings of processors that only exist in these tests. Nothing here loads a library, asks
//! Windows or reads the hardware.

use super::topology::{CORE, GROUP, GROUP_COUNT, MASK_LENGTH, MASKS, NODE, NODE_NUMBER, SIZE};
use super::*;
use std::{cell::Cell, collections::VecDeque, ops::Range, rc::Rc, sync::mpsc};

/// For threads that have to answer, on a PC that is busy with something else.
const PATIENCE: Duration = Duration::from_secs(20);

/// What Windows writes about processors that belong together, with a mask for every group.
fn record(relation: i32, number: u32, masks: &[(u16, usize)]) -> Vec<u8> {
    let mut record = vec![0_u8; MASKS + masks.len() * MASK_LENGTH];
    let size = record.len() as u32;
    let mut write = |at: usize, bytes: &[u8]| record[at..][..bytes.len()].copy_from_slice(bytes);
    write(0, &relation.to_ne_bytes());
    write(SIZE, &size.to_ne_bytes());
    write(NODE_NUMBER, &number.to_ne_bytes());
    write(GROUP_COUNT, &(masks.len() as u16).to_ne_bytes());
    for (place, (group, mask)) in masks.iter().enumerate() {
        let at = MASKS + place * MASK_LENGTH;
        write(at, &mask.to_ne_bytes());
        write(at + GROUP, &group.to_ne_bytes());
    }
    record
}

/// The processors of a core. All its other fields, such as the efficiency class, are not 0.
fn core(group: u16, mask: usize) -> Vec<u8> {
    record(CORE, 0x0101_0101, &[(group, mask)])
}

fn node(number: u32, masks: &[(u16, usize)]) -> Vec<u8> {
    record(NODE, number, masks)
}

fn pc(records: &[Vec<u8>]) -> Topology {
    Topology::parse(&records.concat()).unwrap()
}

/// The instances of the counter with their idle time, or an error of Windows.
type Answer = Result<Vec<(&'static str, Option<f64>)>, u32>;

/// A counter with an answer to every read, and the time in seconds that each of them takes.
struct Script {
    reads: VecDeque<(f64, Answer)>,
    clock: Rc<Cell<f64>>,
}

impl Counter for Script {
    /// In percent of the time between two reads, added up since the first one.
    type Idle = f64;

    fn read(&mut self, mut each: impl FnMut(&str, Option<f64>)) -> Result<(), u32> {
        let (takes_s, answer) = self.reads.pop_front().expect("Nobody reads that often");
        self.clock.set(self.clock.get() + takes_s);
        for (name, idle) in answer? {
            each(name, idle);
        }
        Ok(())
    }

    fn percent(&self, before: f64, now: f64) -> Option<f64> {
        // PDH refuses a counter that went back.
        (now >= before).then_some(now - before)
    }
}

mod topology {
    use super::*;

    /// The names of all processors, each behind the instance that the counter has for it.
    fn names<const N: usize>(pc: &Topology, listed: [(u32, u32); N]) -> Vec<String> {
        let listed = listed.map(|(first, second)| Instance(first, second));
        let names = pc.names(&BTreeSet::from(listed)).unwrap();
        names
            .into_iter()
            .map(|(Instance(first, second), name)| format!("{first},{second} {name}"))
            .collect()
    }

    #[test]
    fn cores_and_threads_count_from_one_in_the_order_of_their_processors() {
        // Windows promises no order, and there are caches and packages in between.
        let pc = pc(&[
            core(0, 0b10_0000),
            record(2, 7, &[(0, 0b1111)]),
            core(0, 0b1100),
            node(0, &[(0, 0b11_1111)]),
            core(0, 0b1_0000),
            core(0, 0b11),
        ]);
        assert_eq!(
            names(&pc, [(0, 0), (0, 5)]),
            [
                "0,0 CPU Core #1 Thread #1",
                "0,1 CPU Core #1 Thread #2",
                "0,2 CPU Core #2 Thread #1",
                "0,3 CPU Core #2 Thread #2",
                "0,4 CPU Core #3",
                "0,5 CPU Core #4",
            ]
        );
    }

    #[test]
    fn threads_of_a_core_need_not_be_neighbours() {
        let pc = pc(&[core(0, 0b0101), core(0, 0b1010), node(0, &[(0, 0b1111)])]);
        assert_eq!(
            names(&pc, [(0, 3)]),
            [
                "0,0 CPU Core #1 Thread #1",
                "0,1 CPU Core #2 Thread #1",
                "0,2 CPU Core #1 Thread #2",
                "0,3 CPU Core #2 Thread #2",
            ]
        );
    }

    #[test]
    fn the_numbers_go_on_in_the_next_group() {
        let mut records = vec![node(1, &[(1, 0xff)]), node(0, &[(0, usize::MAX)])];
        records.extend((0..4).map(|place| core(1, 0b11 << (2 * place))));
        records.extend((0..32).map(|place| core(0, 0b11 << (2 * place))));
        let names = names(&pc(&records), [(0, 63), (1, 0)]);
        assert_eq!(names.len(), 72);
        assert_eq!(names[63], "0,63 CPU Core #32 Thread #2");
        assert_eq!(names[64], "1,0 CPU Core #33 Thread #1");
        assert_eq!(names[71], "1,7 CPU Core #36 Thread #2");
    }

    #[test]
    fn the_counter_tells_whether_it_means_nodes_or_groups() {
        let two_nodes = pc(&[
            core(0, 0b0001),
            core(0, 0b0010),
            core(0, 0b0100),
            core(0, 0b1000),
            node(0, &[(0, 0b0011)]),
            node(1, &[(0, 0b1100)]),
        ]);
        let two_groups = pc(&[
            core(0, 0b01),
            core(0, 0b10),
            core(1, 0b01),
            core(1, 0b10),
            node(0, &[(0, 0b11), (1, 0b11)]),
        ]);
        let one_row = [
            "0,0 CPU Core #1",
            "0,1 CPU Core #2",
            "0,2 CPU Core #3",
            "0,3 CPU Core #4",
        ];
        let two_rows = [
            "0,0 CPU Core #1",
            "0,1 CPU Core #2",
            "1,0 CPU Core #3",
            "1,1 CPU Core #4",
        ];
        assert_eq!(names(&two_nodes, [(0, 0), (1, 1)]), two_rows);
        assert_eq!(names(&two_nodes, [(0, 0), (0, 3)]), one_row);
        assert_eq!(names(&two_groups, [(0, 0), (0, 3)]), one_row);
        assert_eq!(names(&two_groups, [(0, 0), (1, 1)]), two_rows);
    }

    #[test]
    fn a_node_comes_before_a_group_if_both_fit() {
        let pc = pc(&[
            core(0, 1),
            core(1, 1),
            node(0, &[(1, 1)]),
            node(1, &[(0, 1)]),
        ]);
        assert_eq!(
            names(&pc, [(0, 0), (1, 0)]),
            ["1,0 CPU Core #1", "0,0 CPU Core #2"]
        );
    }

    #[test]
    fn nodes_only_count_if_they_have_all_processors() {
        let cores = [core(0, 0b01), core(0, 0b10)];
        // Windows did not always tell how many groups a node has.
        let mut old = [node(0, &[(0, 0b01)]), node(1, &[(0, 0b10)])];
        for node in &mut old {
            node[GROUP_COUNT] = 0;
        }
        let complete = pc(&[cores.concat(), old.concat()]);
        let half = pc(&[cores.concat(), old[0].clone()]);
        let by_node = ["0,0 CPU Core #1", "1,0 CPU Core #2"];
        let by_group = ["0,0 CPU Core #1", "0,1 CPU Core #2"];
        assert_eq!(names(&complete, [(1, 0)]), by_node);
        assert_eq!(names(&half, [(0, 0)]), by_group);
    }

    #[test]
    fn processors_that_this_pc_does_not_have_are_not_named() {
        let pc = pc(&[core(0, 0b11), node(0, &[(0, 0b11)])]);
        for stranger in [Instance(0, 2), Instance(1, 0)] {
            let listed = BTreeSet::from([Instance(0, 0), stranger]);
            assert!(pc.names(&listed).is_none(), "{stranger:?}");
        }
    }

    #[test]
    fn a_damaged_answer_is_refused() {
        let whole = core(0, 0b11);
        let changed = |at: usize, byte: u8| {
            let mut answer = whole.clone();
            answer[at] = byte;
            answer
        };
        let size = whole.len();
        for answer in [
            Vec::new(),
            whole[..SIZE].to_vec(),
            whole[..size - 1].to_vec(),
            changed(SIZE, 0),
            changed(SIZE, size as u8 + 1),
            // Two masks, of which the record only has one.
            changed(GROUP_COUNT, 2),
            // No core, one without a processor, and two with the same one.
            node(0, &[(0, 0b11)]),
            core(0, 0),
            [core(0, 0b011), core(0, 0b110)].concat(),
        ] {
            assert!(Topology::parse(&answer).is_err(), "{answer:?}");
        }
        assert!(Topology::parse(&whole).is_ok());
    }

    #[test]
    fn only_a_pair_of_numbers_is_a_single_processor() {
        assert_eq!(Instance::from_name("0,0"), Some(Instance(0, 0)));
        assert_eq!(Instance::from_name("1,63"), Some(Instance(1, 63)));
        for name in [
            "",
            ",",
            "0",
            "0,",
            ",0",
            "_Total",
            "0,_Total",
            "0,1,2",
            "0, 1",
            "0,+1",
            "-1,0",
            "0,1#1",
            "0,4294967296",
        ] {
            assert_eq!(Instance::from_name(name), None, "{name}");
        }
    }
}

mod loads {
    use super::*;

    /// Reads a counter. For every read there is when it begins and how long it takes, in seconds,
    /// and what it tells.
    fn poll<const N: usize>(reads: [(f64, f64, Answer); N]) -> Vec<Update> {
        let clock = Rc::new(Cell::new(0.0));
        let mut counter = Script {
            reads: VecDeque::new(),
            clock: Rc::clone(&clock),
        };
        let mut begins = Vec::new();
        for (began_s, takes_s, answer) in reads {
            begins.push(began_s);
            counter.reads.push_back((takes_s, answer));
        }
        let mut meter = Meter::new(counter, 3.0);
        let read = |began_s| {
            clock.set(began_s);
            meter.poll(|| clock.get())
        };
        begins.into_iter().map(read).collect()
    }

    fn loads(update: &Update) -> Vec<Option<f64>> {
        update.loads.values().copied().collect()
    }

    fn problems(updates: &[Update]) -> Vec<Option<Problem>> {
        let problems = updates.iter().map(|update| &update.problem);
        problems.cloned().collect()
    }

    /// An answer about two processors.
    fn two(first: Option<f64>, second: Option<f64>) -> Answer {
        Ok(vec![("0,0", first), ("0,1", second)])
    }

    /// An answer about one processor.
    fn one(idle: f64) -> Answer {
        Ok(vec![("0,0", Some(idle))])
    }

    #[test]
    fn a_load_is_about_the_time_between_the_middles_of_two_reads() {
        let idle = |first: f64, second: f64| {
            Ok(vec![
                ("_Total", Some(0.0)),
                ("0,_Total", Some(0.0)),
                ("0,1", Some(second)),
                ("0,0", Some(first)),
            ])
        };
        let updates = poll([(1.0, 0.2, idle(5.0, 5.0)), (2.0, 0.4, idle(30.0, 105.0))]);
        // The first read is only where the time of the second one begins.
        assert!(updates[0].since.is_none() && updates[0].loads.is_empty());
        let since = updates[1].since.clone().unwrap();
        assert!((since.start - 1.1).abs() < 1e-9 && (since.end - 2.2).abs() < 1e-9);
        // In the order of the instances and without the totals.
        assert_eq!(loads(&updates[1]), [Some(75.0), Some(0.0)]);
        assert_eq!(problems(&updates), [None, None]);
    }

    #[test]
    fn a_failed_read_leaves_no_load_on_either_side() {
        let updates = poll([
            (0.0, 0.0, one(0.0)),
            (1.0, 0.0, one(10.0)),
            (2.0, 0.0, Err(5)),
            (3.0, 0.0, one(20.0)),
            (4.0, 0.0, one(60.0)),
        ]);
        let all: Vec<_> = updates.iter().map(loads).collect();
        assert_eq!(
            all,
            [vec![], vec![Some(90.0)], vec![], vec![], vec![Some(60.0)]]
        );
        let failed = Some(Problem::Failed(5));
        assert_eq!(problems(&updates), [None, None, failed, None, None]);
        // The times go on without a hole all the same.
        assert_eq!(updates[2].since, Some(1.0..2.0));
        assert_eq!(updates[3].since, Some(2.0..3.0));
    }

    #[test]
    fn a_processor_without_a_value_leaves_the_others_alone() {
        let updates = poll([
            (0.0, 0.0, two(Some(0.0), Some(0.0))),
            (1.0, 0.0, two(Some(10.0), None)),
            (2.0, 0.0, two(Some(20.0), Some(40.0))),
            (3.0, 0.0, two(Some(30.0), Some(70.0))),
            // It goes back.
            (4.0, 0.0, two(Some(40.0), Some(1.0))),
        ]);
        assert_eq!(loads(&updates[1]), [Some(90.0), None]);
        assert_eq!(loads(&updates[2]), [Some(90.0), None]);
        assert_eq!(loads(&updates[3]), [Some(90.0), Some(70.0)]);
        assert_eq!(loads(&updates[4]), [Some(90.0), None]);
        assert!(problems(&updates).iter().all(Option::is_none));
    }

    #[test]
    fn two_processors_of_one_name_cannot_be_told_apart() {
        let read = |idle: f64| {
            Ok(vec![
                ("0,0", Some(idle)),
                ("0,1", Some(idle)),
                ("0,1", Some(2.0 * idle)),
            ])
        };
        let updates = poll([(0.0, 0.0, read(0.0)), (1.0, 0.0, read(10.0))]);
        assert_eq!(loads(&updates[1]), [Some(90.0), None]);
    }

    #[test]
    fn a_counter_without_a_valid_processor_has_no_loads() {
        let totals = || Ok(vec![("0,_Total", Some(1.0)), ("_Total", Some(1.0))]);
        let updates = poll([
            (0.0, 0.0, totals()),
            (1.0, 0.0, two(None, None)),
            (2.0, 0.0, one(1.0)),
        ]);
        assert_eq!(problems(&updates), vec![Some(Problem::NoValues); 3]);
        assert!(updates.iter().all(|update| update.loads.is_empty()));
    }

    #[test]
    fn a_counter_that_stands_still_is_not_a_full_load() {
        let updates = poll([
            (0.0, 0.0, two(Some(7.0), Some(7.0))),
            (1.0, 0.0, two(Some(7.0), Some(7.0))),
            (2.0, 0.0, two(Some(7.0), Some(27.0))),
            (3.0, 0.0, two(Some(7.0), Some(27.0))),
        ]);
        assert_eq!(updates[1].problem, Some(Problem::StandsStill));
        assert!(updates[1].loads.is_empty());
        // One of them was idle, so the counter works and the other one was busy.
        assert_eq!(loads(&updates[2]), [Some(100.0), Some(80.0)]);
        assert_eq!(loads(&updates[3]), [Some(100.0), Some(100.0)]);
    }

    #[test]
    fn more_idle_time_than_time_is_only_right_by_a_little() {
        let updates = poll([
            (0.0, 0.0, one(0.0)),
            (1.0, 0.0, one(104.0)),
            (2.0, 0.0, one(304.0)),
        ]);
        assert_eq!(loads(&updates[1]), [Some(0.0)]);
        assert_eq!(updates[2].problem, Some(Problem::NoValues));
    }

    #[test]
    fn a_pc_that_slept_and_a_slow_read_have_no_load() {
        let updates = poll([
            (0.0, 0.0, one(0.0)),
            (1.0, 0.0, one(50.0)),
            // A minute of sleep.
            (61.0, 0.0, one(51.0)),
            (62.0, 0.0, one(101.0)),
            // Nobody knows when this one was made.
            (63.0, 0.6, one(151.0)),
            (64.0, 0.0, one(201.0)),
            (65.0, 0.0, one(251.0)),
        ]);
        let half = vec![Some(50.0)];
        let all: Vec<_> = updates.iter().map(loads).collect();
        assert_eq!(
            all,
            [
                vec![],
                half.clone(),
                vec![],
                half.clone(),
                vec![],
                vec![],
                half
            ]
        );
        assert_eq!(updates[2].problem, Some(Problem::Paused));
        assert_eq!(updates[4].problem, Some(Problem::Late));
    }
}

mod log {
    use super::*;

    const PATIENCE_S: f64 = 3.0;

    /// A read that has loads of the processors `0,0`, `0,1` and so on.
    fn loaded(since: Range<f64>, loads: &[Option<f64>]) -> Update {
        let loads = loads.iter().zip(0..);
        let loads = loads.map(|(&load, number)| (Instance(0, number), load));
        Update {
            since: Some(since),
            loads: loads.collect(),
            problem: None,
        }
    }

    /// A read that has none.
    fn empty(since: Option<Range<f64>>, problem: Option<Problem>) -> Update {
        Update {
            since,
            loads: Default::default(),
            problem,
        }
    }

    /// One core with two threads.
    fn known() -> Result<Topology, String> {
        Ok(pc(&[core(0, 0b11), node(0, &[(0, 0b11)])]))
    }

    fn unknown() -> Result<Topology, String> {
        Err("Nobody knows them".to_owned())
    }

    /// Adds every read when its time ends. The first one ends after half a second.
    fn filled<const N: usize>(topology: &Result<Topology, String>, updates: [Update; N]) -> Log {
        let mut log = Log::default();
        for update in updates {
            let since = update.since.as_ref();
            let end_s = since.map_or(0.5, |since| since.end);
            log.add(end_s, update, topology);
        }
        log
    }

    fn samples(track: &SensorTrack) -> Vec<(f64, Option<f64>)> {
        let pair = |sample: &Sample| (sample.time_s, sample.value);
        track.samples.iter().map(pair).collect()
    }

    fn labels(track: &SensorTrack) -> [&str; 4] {
        [&track.key, &track.name, &track.kind, &track.unit]
    }

    #[test]
    fn a_track_begins_with_its_first_load_and_keeps_every_gap_after_it() {
        let failed = Some(Problem::Failed(5));
        let log = filled(
            &known(),
            [
                empty(None, None),
                loaded(0.5..1.5, &[Some(10.0), None]),
                loaded(1.5..2.5, &[Some(20.0), Some(30.0)]),
                empty(Some(2.5..3.5), failed),
                loaded(3.5..5.5, &[None, Some(40.0)]),
            ],
        );
        let (tracks, warnings) = log.finish(6.0, PATIENCE_S);
        assert_eq!(
            tracks.iter().map(labels).collect::<Vec<_>>(),
            [
                [
                    "/cpu-logical/0/load/0",
                    "CPU Core #1 Thread #1",
                    "Load",
                    "%"
                ],
                [
                    "/cpu-logical/1/load/0",
                    "CPU Core #1 Thread #2",
                    "Load",
                    "%"
                ],
            ]
        );
        // Every sample is in the middle of its time, and both tracks share them.
        assert_eq!(
            samples(&tracks[0]),
            [
                (1.0, Some(10.0)),
                (2.0, Some(20.0)),
                (3.0, None),
                (4.5, None)
            ]
        );
        assert_eq!(
            samples(&tracks[1]),
            [(2.0, Some(30.0)), (3.0, None), (4.5, Some(40.0))]
        );
        assert_eq!(warnings, [""; 0]);
    }

    #[test]
    fn a_monitor_only_keeps_the_last_sample_and_also_a_gap() {
        let topology = known();
        let mut log = Log {
            monitor_only: true,
            ..Log::default()
        };
        for second in 1..=100 {
            let end_s = f64::from(second);
            let since = end_s - 1.0..end_s;
            log.add(end_s, loaded(since, &[Some(end_s), Some(0.0)]), &topology);
            let latest = log.latest(end_s, PATIENCE_S);
            assert_eq!(samples(&latest[0]), [(end_s - 0.5, Some(end_s))]);
            assert_eq!(log.sensors[0].track.samples.len(), 1);
        }
        log.add(101.0, empty(Some(100.0..101.0), None), &topology);
        let (tracks, _) = log.finish(101.0, PATIENCE_S);
        assert_eq!(samples(&tracks[0]), [(100.5, None)]);
    }

    #[test]
    fn a_long_recording_keeps_its_newest_samples_and_says_so() {
        let loads = [Some(50.0); MAX_PROCESSORS];
        let mut log = filled(&unknown(), [loaded(0.0..1.0, &loads)]);
        let most = MAX_SAMPLES / MAX_PROCESSORS;
        for sensor in &mut log.sensors {
            let samples = (0..most).map(|second| Sample {
                time_s: second as f64,
                value: Some(1.0),
            });
            sensor.track.samples = samples.collect();
        }

        let end_s = most as f64;
        let since = end_s - 1.0..end_s + 1.0;
        log.add(end_s + 1.0, loaded(since, &loads), &unknown());
        let (tracks, warnings) = log.finish(end_s + 1.0, PATIENCE_S);
        let total: usize = tracks.iter().map(|track| track.samples.len()).sum();
        assert!(total <= MAX_SAMPLES);
        for track in &tracks {
            assert_eq!(track.samples.len(), most - most / 4 + 1);
            assert_eq!(track.samples[0].time_s, (most / 4) as f64);
            assert_eq!(track.samples.last().unwrap().time_s, end_s);
        }
        let is_told = |warning: &String| warning.contains("Those of its first 33 minutes");
        assert!(warnings.iter().any(is_told), "{warnings:?}");
    }

    #[test]
    fn more_processors_than_fit_are_left_out_and_counted() {
        let loads = [Some(50.0); MAX_PROCESSORS + 2];
        let log = filled(&unknown(), [loaded(0.0..1.0, &loads)]);
        let (tracks, warnings) = log.finish(1.0, PATIENCE_S);
        assert_eq!(tracks.len(), 128);
        assert_eq!(tracks[127].key, "/cpu-logical/127/load/0");
        let told = "Only the first 128 of 130 logical processors were recorded.";
        assert!(warnings.iter().any(|warning| warning == told));
    }

    #[test]
    fn processors_without_known_cores_only_have_numbers() {
        // The counter also lists more processors than the core has threads.
        for (topology, listed) in [(unknown(), 2), (known(), 3)] {
            let loads = [Some(50.0); 3];
            let log = filled(&topology, [loaded(0.0..1.0, &loads[..listed])]);
            let status = log.status(1.0, PATIENCE_S).unwrap();
            let (tracks, warnings) = log.finish(1.0, PATIENCE_S);
            assert_eq!(tracks.len(), listed);
            assert_eq!(tracks[1].key, "/cpu-logical/1/load/0");
            assert_eq!(tracks[1].name, "CPU Logical Core 1");
            assert_eq!(warnings, [format!("{status}.")]);
        }
    }

    #[test]
    fn an_old_load_never_looks_like_a_current_one() {
        let mut log = filled(&known(), [loaded(0.0..1.0, &[Some(10.0), Some(20.0)])]);
        let last = |log: &Log, now_s| samples(&log.latest(now_s, PATIENCE_S)[0]);
        assert_eq!(last(&log, 4.0), [(0.5, Some(10.0))]);
        assert_eq!(last(&log, 4.5), [(4.5, None)]);
        // The thread has given up.
        log.end(Problem::Failed(5));
        assert_eq!(last(&log, 1.5), [(1.5, None)]);
        // The recording keeps what was read.
        let (tracks, _) = log.finish(4.5, PATIENCE_S);
        assert_eq!(samples(&tracks[0]), [(0.5, Some(10.0))]);
    }

    #[test]
    fn the_status_is_the_problem_of_the_moment() {
        let topology = known();
        let mut log = Log::default();
        let status = |log: &Log, now_s| log.status(now_s, PATIENCE_S);
        assert_eq!(status(&log, 3.0), None);
        let waiting = status(&log, 3.5).unwrap();
        assert!(waiting.contains("did not answer"), "{waiting}");

        let failed = Some(Problem::Failed(0xC000_0BC6));
        log.add(4.0, empty(Some(3.0..4.0), failed), &topology);
        let failed = status(&log, 4.0).unwrap();
        assert!(failed.ends_with("(error 0xC0000BC6)"), "{failed}");
        // The next read works, but there is nothing to compare it with.
        log.add(5.0, empty(Some(4.0..5.0), None), &topology);
        assert_eq!(status(&log, 5.0), Some(failed));
        log.add(6.0, loaded(5.0..6.0, &[Some(1.0), Some(2.0)]), &topology);
        assert_eq!(status(&log, 6.0), None);
    }

    #[test]
    fn a_recording_without_loads_says_why() {
        let missing = |log: Log, end_s| {
            let (tracks, warnings) = log.finish(end_s, PATIENCE_S);
            assert!(tracks.is_empty());
            assert_eq!(warnings.len(), 1);
            let text = warnings[0].strip_prefix("Logical processor loads are missing. ");
            text.unwrap().to_owned()
        };
        assert_eq!(
            missing(filled(&known(), [empty(None, None)]), 1.0),
            "The recording was too short to measure one."
        );
        let waiting = missing(Log::default(), 10.0);
        assert!(waiting.contains("did not answer"), "{waiting}");
        let mut refused = Log::default();
        refused.end(Problem::Unavailable(0xC000_0BB8));
        let refused = missing(refused, 10.0);
        assert!(refused.ends_with("(error 0xC0000BB8)."), "{refused}");
        let still = Some(Problem::StandsStill);
        let still = filled(&known(), [empty(Some(0.0..1.0), still)]);
        assert!(missing(still, 1.0).contains("no idle time"));
    }

    #[test]
    fn only_a_long_outage_or_an_early_end_is_worth_a_warning() {
        let first = || loaded(0.0..1.0, &[Some(10.0), Some(20.0)]);
        let failed = |since| empty(Some(since), Some(Problem::Failed(5)));
        let short = filled(&known(), [first(), failed(1.0..2.0), failed(2.0..4.0)]);
        assert_eq!(short.finish(5.0, PATIENCE_S).1, [""; 0]);

        let long = filled(&known(), [first(), failed(1.0..2.0), failed(2.0..5.0)]);
        let (_, warnings) = long.finish(5.0, PATIENCE_S);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("missing for 4 s"), "{warnings:?}");

        let early = "Logical processor loads stopped early. ";
        // The last read never came back.
        let hanging = filled(&known(), [first()]);
        let (tracks, warnings) = hanging.finish(9.0, PATIENCE_S);
        assert_eq!(samples(&tracks[1]), [(0.5, Some(20.0))]);
        assert!(warnings[0].starts_with(early), "{warnings:?}");
        let mut crashed = filled(&known(), [first()]);
        crashed.end(Problem::Crashed);
        let (_, warnings) = crashed.finish(2.0, PATIENCE_S);
        assert!(warnings[0].starts_with(early), "{warnings:?}");
        assert!(
            warnings[0].ends_with("stopped unexpectedly."),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_processor_that_never_had_a_load_is_counted() {
        let log = filled(&known(), [loaded(0.0..1.0, &[Some(10.0), None])]);
        let (tracks, warnings) = log.finish(1.0, PATIENCE_S);
        assert_eq!(tracks.len(), 1);
        assert_eq!(
            warnings,
            ["1 of 2 logical processors never had a valid load."]
        );
    }
}

mod recorder {
    use super::*;

    const QUICK: Duration = Duration::from_millis(5);

    /// A counter of one processor that is busy for three quarters of the time.
    struct Endless<F> {
        reads: u32,
        on_read: F,
    }

    impl<F: FnMut(u32)> Counter for Endless<F> {
        /// In percent of the time between two reads, added up.
        type Idle = f64;

        fn read(&mut self, mut each: impl FnMut(&str, Option<f64>)) -> Result<(), u32> {
            self.reads += 1;
            (self.on_read)(self.reads);
            each("0,0", Some(25.0 * f64::from(self.reads)));
            Ok(())
        }

        fn percent(&self, before: f64, now: f64) -> Option<f64> {
            Some(now - before)
        }
    }

    /// Starts a recording that calls `on_read` with the number of every read.
    fn start(interval: Duration, on_read: impl FnMut(u32) + Send + 'static) -> Recorder {
        let open = move || {
            Ok(Source {
                counter: Endless { reads: 0, on_read },
                topology: Ok(pc(&[core(0, 1), node(0, &[(0, 1)])])),
            })
        };
        Recorder::run(Instant::now(), interval, false, open).unwrap()
    }

    fn wait_for(mut happened: impl FnMut() -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !happened() {
            assert!(Instant::now() < deadline, "It never happened");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_recording_has_every_load_in_its_order() {
        let (sender, reads) = mpsc::channel();
        let recorder = start(QUICK, move |read| {
            // Nobody listens after the fifth one.
            let _ = sender.send(read);
        });
        for expected in 1..=5 {
            assert_eq!(reads.recv_timeout(PATIENCE), Ok(expected));
        }
        assert_eq!(recorder.status(), None);
        assert_eq!(recorder.latest()[0].samples.len(), 1);
        let (tracks, warnings) = recorder.finish();
        assert_eq!(warnings, [""; 0]);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].name, "CPU Core #1");
        let samples = &tracks[0].samples;
        assert!(samples.len() >= 3);
        assert!(samples[0].time_s >= 0.0);
        assert!(samples.is_sorted_by(|a, b| a.time_s < b.time_s));
        // A PC that is far too busy can leave a gap.
        let mut loads = samples.iter().filter_map(|sample| sample.value);
        assert!(loads.all(|load| load == 75.0));
    }

    #[test]
    fn a_read_that_hangs_does_not_hold_up_the_end() {
        let (release, released) = mpsc::channel::<()>();
        let (is_open, closed) = mpsc::channel::<()>();
        let (sender, reads) = mpsc::channel();
        let recorder = start(QUICK, move |read| {
            // Dropped with the counter.
            let _is_open = &is_open;
            let _ = sender.send(read);
            if read == 3 {
                // Nothing is ever sent, so this waits until the other end is dropped.
                let _ = released.recv();
            }
        });
        for expected in 1..=3 {
            assert_eq!(reads.recv_timeout(PATIENCE), Ok(expected));
        }

        let began = Instant::now();
        let (tracks, _) = recorder.finish();
        assert!(began.elapsed() < SHUTDOWN_LIMIT + PATIENCE / 2);
        assert_eq!(tracks[0].samples.len(), 1);
        assert_eq!(tracks[0].samples[0].value, Some(75.0));

        // Its thread was not given up: it closes the counter as soon as Windows answers.
        assert_eq!(closed.try_recv(), Err(mpsc::TryRecvError::Empty));
        drop(release);
        assert_eq!(
            closed.recv_timeout(PATIENCE),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_dropped_recorder_wakes_and_ends_its_thread() {
        let (is_open, closed) = mpsc::channel::<()>();
        let (sender, reads) = mpsc::channel();
        // It sleeps for much longer than this test lasts.
        let recorder = start(100 * PATIENCE, move |read| {
            let _is_open = &is_open;
            let _ = sender.send(read);
        });
        assert_eq!(reads.recv_timeout(PATIENCE), Ok(1));
        drop(recorder);
        assert_eq!(
            closed.recv_timeout(PATIENCE),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_recording_ends_when_it_is_told_to_and_not_when_it_is_collected() {
        let (is_open, closed) = mpsc::channel::<()>();
        let recorder = start(QUICK, move |_| {
            let _is_open = &is_open;
        });
        wait_for(|| !recorder.latest().is_empty());
        recorder.request_stop();
        let end_s = recorder.shared.end_s();
        assert_eq!(
            closed.recv_timeout(PATIENCE),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        assert!(recorder.shared.now() > end_s);
        assert_eq!(recorder.shared.end_s(), end_s);
        let (tracks, _) = recorder.finish();
        assert!(tracks[0].samples.last().unwrap().time_s < end_s);
    }

    #[test]
    fn a_counter_that_windows_does_not_have_is_told() {
        let open = || Err::<Source<Script>, _>(Problem::Unavailable(0xC000_0BB8));
        let recorder = Recorder::run(Instant::now(), QUICK, false, open).unwrap();
        wait_for(|| recorder.status().is_some());
        let status = recorder.status().unwrap();
        assert!(status.ends_with("(error 0xC0000BB8)"), "{status}");
        assert!(recorder.latest().is_empty());
        let (tracks, warnings) = recorder.finish();
        assert!(tracks.is_empty());
        assert_eq!(
            warnings,
            [format!("Logical processor loads are missing. {status}.")]
        );
    }

    #[test]
    fn a_panic_ends_the_loads_but_keeps_those_before_it() {
        let recorder = start(QUICK, |read| {
            assert!(read < 3, "The third read is a mistake.\nMore about it.");
        });
        wait_for(|| recorder.status().is_some());
        let status = recorder.status().unwrap();
        assert!(status.ends_with("stopped unexpectedly"), "{status}");
        assert!(!status.contains("The third read") && !status.contains("More about it"));
        assert_eq!(recorder.latest()[0].samples[0].value, None);
        let (tracks, warnings) = recorder.finish();
        assert_eq!(tracks[0].samples.len(), 1);
        assert_eq!(tracks[0].samples[0].value, Some(75.0));
        assert_eq!(
            warnings,
            [format!("Logical processor loads stopped early. {status}.")]
        );
    }

    #[test]
    fn a_recorder_can_move_to_another_thread() {
        fn can_move<T: Send + 'static>() {}
        can_move::<Recorder>();
    }

    #[cfg(not(windows))]
    #[test]
    fn other_systems_are_refused() {
        assert!(Recorder::start(Instant::now(), MIN_INTERVAL, false).is_err());
    }
}
