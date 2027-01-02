use super::*;

#[test]
fn strict_skips_count_whole_fractional_periods_at_the_exact_stall_boundary() {
    for (fps, duration, skipped) in [(60., 50., 2), (60., 100., 5), (120., 25., 2)] {
        for policy in [Policy::Strict, Policy::Cadence, Policy::Balanced] {
            let result = simulate_with_policy(fps, &[duration, 2.], policy).unwrap();
            assert_eq!(result[0].skipped_slots, skipped);
            assert_eq!(result[1].skipped_slots, 0);
            if policy == Policy::Strict {
                assert!(result[1].interval_ms >= 1000. / fps);
            }
        }
    }
}

#[test]
fn strict_mode_never_shortens_the_interval_after_a_late_frame() {
    let work = [4., 25., 4., 4.];
    let strict = simulate_with_policy(100., &work, Policy::Strict).unwrap();
    assert_eq!(
        strict.iter().map(|f| f.interval_ms).collect::<Vec<_>>(),
        [10., 25., 10., 10.]
    );
    assert_eq!(strict[1].skipped_slots, 1);
    assert_eq!(strict[1].late_ms, 15.);
    assert_eq!(simulate(100., &work).unwrap()[2].interval_ms, 5.);
}

#[test]
fn strict_period_rounds_up_and_policy_changes_preserve_the_last_release() {
    let mut pacer = Pacer::with_policy(60_000. / 1001., Policy::Strict).unwrap();
    let mut clock = VirtualClock(Duration::ZERO);
    assert_eq!(pacer.schedule.wait(&mut clock), PaceSample::default());
    assert_eq!(pacer.schedule.wait(&mut clock).interval_ms, 16.683334);
    pacer.set_policy(Policy::Cadence);
    let first = pacer.schedule.wait(&mut clock);
    assert_eq!(first.interval_ms, 16.683333);
    pacer.set_policy(Policy::Cadence);
    assert_eq!(pacer.schedule.wait(&mut clock).interval_ms, 16.683334);
    pacer.set_policy(Policy::Strict);
    pacer.set_rate(100.).unwrap();
    assert_eq!(pacer.schedule.wait(&mut clock).interval_ms, 10.);
    pacer.reset();
    assert_eq!(pacer.schedule.wait(&mut clock), PaceSample::default());
}
use serde_json::json;
use std::cell::Cell;

const NTSC: f64 = 60_000.0 / 1001.0;

/// Where the clock of a test begins. The grid must not depend on it.
const START: Duration = Duration::from_secs(1234);

/// Time that only passes while the pacer sleeps or a test adds some work.
struct FakeClock<F> {
    now: Duration,
    /// How long a sleep really lasts, given how long it should.
    lasts: F,
    sleeps: Vec<Duration>,
}

impl<F: FnMut(Duration) -> Duration> FakeClock<F> {
    fn new(lasts: F) -> Self {
        Self {
            now: START,
            lasts,
            sleeps: Vec::new(),
        }
    }
}

impl<F: FnMut(Duration) -> Duration> Clock for FakeClock<F> {
    fn now(&self) -> Duration {
        self.now
    }

    fn sleep(&mut self, duration: Duration) {
        self.sleeps.push(duration);
        self.now += (self.lasts)(duration);
    }
}

#[test]
fn balanced_absorbs_small_wake_errors_but_restarts_after_a_quarter_period() {
    for (us, next_ms) in [
        (200, 9.8),
        (2499, 7.501),
        (2500, 10.),
        (9900, 10.),
        (21000, 10.),
    ] {
        let mut late = Some(Duration::from_micros(us));
        let mut clock = FakeClock::new(|duration| duration + late.take().unwrap_or_default());
        let mut pacer = Pacer::with_policy(100., Policy::Balanced).unwrap();
        pacer.schedule.wait(&mut clock);
        let delayed = pacer.schedule.wait(&mut clock);
        assert_eq!(delayed.skipped_slots, us / 10000);
        assert_eq!(pacer.schedule.wait(&mut clock).interval_ms, next_ms);
    }
}

#[test]
fn balanced_does_not_shorten_the_frame_after_late_work() {
    let samples = simulate_with_policy(100., &[10.1, 1., 25., 1.], Policy::Balanced).unwrap();
    assert_eq!(
        samples.iter().map(|s| s.interval_ms).collect::<Vec<_>>(),
        [10.1, 10., 25., 10.]
    );
    assert_eq!(samples[2].skipped_slots, 1);
}

#[test]
fn balanced_repeated_small_oversleeps_do_not_drift_at_fractional_rates() {
    let extra = Duration::from_micros(200);
    let mut clock = FakeClock::new(|d| d + extra);
    let mut pacer = Pacer::with_policy(NTSC, Policy::Balanced).unwrap();
    pacer.schedule.wait(&mut clock);
    for slot in 1..=6000 {
        let sample = pacer.schedule.wait(&mut clock);
        assert_eq!(sample.skipped_slots, 0);
        assert_eq!(clock.now() - START, deadline(NTSC, slot) + extra);
    }
}

/// Repeatable noise from a linear congruential generator.
struct Noise(u64);

impl Noise {
    fn up_to(&mut self, most: Duration) -> Duration {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        most.mul_f64((self.0 >> 32) as f64 / f64::from(u32::MAX))
    }
}

/// A schedule whose grid began at [`START`].
fn started(fps: f64) -> Schedule {
    let mut schedule = Schedule::new(fps).unwrap();
    let mut clock = FakeClock::new(|asked| asked);
    assert_eq!(schedule.wait(&mut clock), PaceSample::default());
    assert!(clock.sleeps.is_empty());
    schedule
}

fn ms(count: u64) -> Duration {
    Duration::from_millis(count)
}

fn us(count: u64) -> Duration {
    Duration::from_micros(count)
}

/// Wait, interval, lateness and skipped slots of every simulated frame.
fn paced(fps: f64, work_ms: &[f64]) -> Vec<(f64, f64, f64, u64)> {
    let frames = simulate(fps, work_ms).unwrap();
    let work: Vec<f64> = frames.iter().map(|frame| frame.work_ms).collect();
    assert_eq!(work, work_ms);
    let row = |f: &SimulatedFrame| (f.wait_ms, f.interval_ms, f.late_ms, f.skipped_slots);
    frames.iter().map(row).collect()
}

#[test]
fn uneven_work_in_time_makes_even_releases() {
    assert_eq!(
        paced(100.0, &[2.0, 8.0, 0.0, 9.999_999, 10.0]),
        [
            (8.0, 10.0, 0.0, 0),
            (2.0, 10.0, 0.0, 0),
            (10.0, 10.0, 0.0, 0),
            (0.000_001, 10.0, 0.0, 0),
            // Work that ends exactly at the deadline is in time.
            (0.0, 10.0, 0.0, 0),
        ]
    );
}

#[test]
fn a_missed_deadline_does_not_move_the_grid() {
    assert_eq!(
        paced(100.0, &[12.0, 4.0, 4.0]),
        [(0.0, 12.0, 2.0, 0), (4.0, 8.0, 0.0, 0), (6.0, 10.0, 0.0, 0)]
    );
    let by_a_nanosecond = (0.0, 10.000_001, 0.000_001, 0);
    assert_eq!(paced(100.0, &[10.000_001]), [by_a_nanosecond]);
}

#[test]
fn a_stall_skips_slots_and_no_burst_follows() {
    assert_eq!(
        paced(100.0, &[35.0, 4.0, 4.0]),
        [
            (0.0, 35.0, 25.0, 2),
            (1.0, 5.0, 0.0, 0),
            (6.0, 10.0, 0.0, 0),
        ]
    );
    // An hour, in which slot 215,784 is the last to begin.
    assert_eq!(
        paced(NTSC, &[3_600_000.0, 0.0, 0.0]),
        [
            (0.0, 3_600_000.0, 3_599_983.316_667, 215_783),
            (13.083_333, 13.083_333, 0.0, 0),
            (16.683_334, 16.683_334, 0.0, 0),
        ]
    );
}

#[test]
fn a_release_at_a_deadline_belongs_to_the_slot_that_begins() {
    assert_eq!(
        paced(100.0, &[20.0, 0.0]),
        [(0.0, 20.0, 10.0, 1), (10.0, 10.0, 0.0, 0)]
    );
    // A nanosecond earlier, that slot is still free for the next frame.
    assert_eq!(
        paced(100.0, &[19.999_999, 0.0]),
        [
            (0.0, 19.999_999, 9.999_999, 0),
            (0.000_001, 0.000_001, 0.0, 0),
        ]
    );
    // Slots 2 and 3 begin at 33.366667 and 50.05 ms. Rounded like that, they are less than one
    // period apart, and still the third slot has begun.
    assert_eq!(
        paced(NTSC, &[0.0, 33.366_667, 0.0])[1..],
        [
            (0.0, 33.366_667, 16.683_333, 1),
            (16.683_333, 16.683_333, 0.0, 0),
        ]
    );
}

#[test]
fn work_that_never_fits_is_never_held_back() {
    assert_eq!(
        paced(100.0, &[15.0; 4]),
        [
            (0.0, 15.0, 5.0, 0),
            (0.0, 15.0, 10.0, 1),
            (0.0, 15.0, 5.0, 0),
            (0.0, 15.0, 10.0, 1),
        ]
    );
}

#[test]
fn late_wake_ups_do_not_add_up() {
    let mut clock = FakeClock::new(|asked| asked + us(600));
    let mut schedule = started(NTSC);
    for _ in 0..216_000 {
        clock.now += ms(5);
        let sample = schedule.wait(&mut clock);
        assert_eq!((sample.late_ms, sample.skipped_slots), (0.6, 0));
    }
    // So many frames at 60000/1001 FPS take exactly 3603.6 s. Only the last wake-up is on top.
    assert_eq!(clock.now - START, ms(3_603_600) + us(600));
}

#[test]
fn deadlines_of_a_fractional_rate_do_not_drift() {
    // 60,000 slots take exactly 1001 s. A period in whole nanoseconds would lose 20 µs of them.
    assert_eq!(deadline(NTSC, 1), Duration::from_nanos(16_683_333));
    assert_eq!(deadline(NTSC, 60_000), Duration::from_secs(1001));
    let day = 87;
    assert_eq!(
        deadline(NTSC, 60_000 * day),
        Duration::from_secs(1001 * day)
    );
    let year = 31_536;
    let error = deadline(NTSC, 60_000 * year).abs_diff(Duration::from_secs(1001 * year));
    assert!(error <= Duration::from_nanos(10), "{error:?}");
}

#[test]
fn jitter_releases_nothing_early_or_twice_in_a_slot() {
    const FRAMES: u64 = 20_000;
    for fps in [1.0, 23.976, NTSC, 144.0, 1000.0] {
        let period = deadline(fps, 1);
        let (mut work, mut wake) = (Noise(1), Noise(2));
        let mut clock = FakeClock::new(|asked| asked + wake.up_to(period / 4));
        let mut schedule = started(fps);
        let mut slot = 0;
        for frame in 1..=FRAMES {
            let before = clock.now;
            // A third of the frames miss their deadline, and a few stall.
            let factor = if frame % 500 == 0 { 9 } else { 1 };
            clock.now += work.up_to(period * 5 / 4) * factor;
            let sample = schedule.wait(&mut clock);

            let now = clock.now - START;
            let due = deadline(fps, slot + 1);
            slot += 1 + sample.skipped_slots;
            assert!(deadline(fps, slot) <= now, "{fps} FPS, frame {frame}");
            assert!(now < deadline(fps, slot + 1), "{fps} FPS, frame {frame}");
            assert_eq!(sample.late_ms, millis(now - due));
            assert_eq!(sample.interval_ms, millis(clock.now - before));
        }
        assert!(slot > FRAMES, "{fps} FPS skipped nothing");
        assert!(clock.sleeps.len() < FRAMES as usize);
    }
}

#[test]
fn a_frame_in_time_sleeps_once_and_a_late_one_not_at_all() {
    let mut clock = FakeClock::new(|asked| asked + us(300));
    let mut schedule = started(100.0);
    clock.now += ms(4);
    schedule.wait(&mut clock);
    assert_eq!(clock.sleeps, [ms(6)]);
    clock.now += ms(12);
    schedule.wait(&mut clock);
    assert_eq!(clock.sleeps, [ms(6)]);
}

#[test]
fn a_thread_woken_early_goes_back_to_sleep() {
    // Every sleep loses a tenth, so 10 ms leave 1 ms, then 100 µs and so on to the last nanosecond.
    let mut clock = FakeClock::new(|asked| asked - asked / 10);
    let mut schedule = started(100.0);
    let sample = schedule.wait(&mut clock);
    assert_eq!(clock.now - START, ms(10));
    assert_eq!(clock.sleeps.len(), 8);
    assert_eq!((sample.wait_ms, sample.late_ms), (10.0, 0.0));
}

#[test]
fn a_wake_up_can_be_late_by_whole_slots() {
    let mut clock = FakeClock::new(|asked| asked + ms(25));
    let mut schedule = started(100.0);
    clock.now += ms(4);
    let expected = PaceSample {
        wait_ms: 31.0,
        interval_ms: 35.0,
        late_ms: 25.0,
        skipped_slots: 2,
    };
    assert_eq!(schedule.wait(&mut clock), expected);
}

#[test]
fn a_new_rate_counts_from_the_last_release() {
    let mut clock = FakeClock::new(|asked| asked);
    let mut schedule = started(50.0);
    // 15 ms late. At 250 FPS that would already be three slots after the deadline.
    clock.now += ms(35);
    schedule.wait(&mut clock);
    schedule.set_rate(250.0).unwrap();
    clock.now += ms(1);
    let expected = PaceSample {
        wait_ms: 3.0,
        interval_ms: 4.0,
        late_ms: 0.0,
        skipped_slots: 0,
    };
    assert_eq!(schedule.wait(&mut clock), expected);
    // A slower rate stretches the frame in progress as well.
    schedule.set_rate(10.0).unwrap();
    assert_eq!(schedule.wait(&mut clock).interval_ms, 100.0);
    assert_eq!(schedule.wait(&mut clock).interval_ms, 100.0);
}

#[test]
fn setting_the_same_rate_every_frame_does_not_drift() {
    let mut clock = FakeClock::new(|asked| asked + us(500));
    let mut schedule = started(100.0);
    for _ in 0..100 {
        schedule.set_rate(100.0).unwrap();
        schedule.wait(&mut clock);
    }
    assert_eq!(clock.now - START, ms(1000) + us(500));
}

#[test]
fn a_refused_rate_changes_nothing() {
    let mut clock = FakeClock::new(|asked| asked);
    let mut schedule = started(100.0);
    for fps in [0.0, -60.0, 0.999, 1000.001, f64::NAN, f64::INFINITY] {
        assert!(Pacer::new(fps).is_err(), "{fps}");
        assert!(simulate(fps, &[1.0]).is_err(), "{fps}");
        assert!(schedule.set_rate(fps).is_err(), "{fps}");
    }
    assert_eq!(schedule.wait(&mut clock).interval_ms, 10.0);
    for fps in [1.0, 1000.0] {
        assert!(Pacer::new(fps).is_ok(), "{fps}");
    }
}

#[test]
fn a_reset_makes_a_break_no_stall() {
    let mut clock = FakeClock::new(|asked| asked);
    let mut schedule = started(100.0);
    clock.now += ms(5003);
    schedule.reset();
    schedule.set_rate(50.0).unwrap();
    assert_eq!(schedule.wait(&mut clock), PaceSample::default());
    assert_eq!(clock.now - START, ms(5003));
    // The new grid begins with that release.
    assert_eq!(schedule.wait(&mut clock).skipped_slots, 0);
    assert_eq!(clock.now - START, ms(5023));
}

#[test]
fn a_simulation_refuses_work_that_is_no_time() {
    assert!(simulate(60.0, &[]).unwrap().is_empty());
    assert!(simulate(60.0, &[LONGEST_WORK_MS]).is_ok());
    for work_ms in [-1.0, f64::NAN, f64::INFINITY, 1.001 * LONGEST_WORK_MS] {
        let error = simulate(60.0, &[1.0, work_ms]).unwrap_err().to_string();
        assert!(error.starts_with("Frame 2 has "), "{error}");
    }
}

#[test]
fn results_serialize_under_their_field_names() {
    let zeros = json!({"wait_ms": 0.0, "interval_ms": 0.0, "late_ms": 0.0, "skipped_slots": 0});
    assert_eq!(serde_json::to_value(PaceSample::default()).unwrap(), zeros);
    let frame = json!({
        "work_ms": 25.0,
        "wait_ms": 0.0,
        "interval_ms": 25.0,
        "late_ms": 15.0,
        "skipped_slots": 1
    });
    let frames = simulate(100.0, &[25.0]).unwrap();
    assert_eq!(serde_json::to_value(frames).unwrap(), json!([frame]));
}

/// Windows on a PC with a free processor, as it was measured: a sleep ends 0.07 to 0.9 ms late.
/// Time also passes while the pacer looks at the clock.
struct Windows {
    now: Cell<Duration>,
    wake: Noise,
    asleep: Duration,
}

impl Windows {
    const LOOK: Duration = Duration::from_nanos(500);
}

impl Clock for Windows {
    const SLACK: Duration = SystemClock::SLACK;

    fn now(&self) -> Duration {
        self.now.set(self.now.get() + Self::LOOK);
        self.now.get()
    }

    fn sleep(&mut self, duration: Duration) {
        let lasted = duration + us(70) + self.wake.up_to(us(830));
        self.now.set(self.now.get() + lasted);
        self.asleep += lasted;
    }
}

/// The host SDK promises that frames in time keep to the limit with two policies and stay just
/// below it with the third. Wake-ups alone would cost strict a tenth of 240 FPS and balanced as
/// much at 1000.
#[test]
fn late_wake_ups_cost_no_policy_its_rate() {
    for fps in [60.0, 144.0, 240.0, 500.0, 1000.0] {
        for policy in [Policy::Cadence, Policy::Balanced, Policy::Strict] {
            let mut clock = Windows {
                now: Cell::new(START),
                wake: Noise(3),
                asleep: Duration::ZERO,
            };
            let mut schedule = Schedule::new(fps).unwrap();
            schedule.policy = policy;
            schedule.wait(&mut clock);
            let began = clock.now.get();
            for frame in 1..=fps as u64 {
                let (before, asleep) = (clock.now.get(), clock.asleep);
                let sample = schedule.wait(&mut clock);
                let case = format!("{policy:?} at {fps} FPS, frame {frame}: {sample:?}");
                assert!(sample.late_ms <= 0.0005, "{case}");
                assert_eq!(sample.skipped_slots, 0, "{case}");
                // The price is a millisecond of CPU time at most.
                let awake = clock.now.get() - before - (clock.asleep - asleep);
                assert!(awake <= SystemClock::SLACK + 2 * Windows::LOOK, "{case}");
            }
            let reached = fps / (clock.now.get() - began).as_secs_f64();
            assert!(
                (0.999 * fps..=fps).contains(&reached),
                "{policy:?} reached {reached} of {fps} FPS"
            );
        }
    }
}

/// The only test in real time, about 7 ms of it. A busy system slows it down but cannot fail it.
#[test]
fn the_system_clock_releases_nothing_early() {
    let began = Instant::now();
    let mut pacer = Pacer::new(1000.0).unwrap();
    assert_eq!(pacer.wait(), PaceSample::default());
    for _ in 0..5 {
        assert!(pacer.wait().interval_ms > 0.0);
    }
    assert!(began.elapsed() >= ms(5));
    pacer.set_rate(500.0).unwrap();
    assert!(pacer.wait().interval_ms >= 2.0);
    pacer.reset();
    assert_eq!(pacer.wait(), PaceSample::default());
}
