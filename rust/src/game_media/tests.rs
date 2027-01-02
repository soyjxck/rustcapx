//! A deterministic source with no HWND, process enumeration, graphics or audio.
use super::*;
use frames::{Frame, Size};
use std::{
    fs,
    sync::atomic::{AtomicBool, Ordering},
};

/// A busy machine can take many seconds to load Media Foundation and to schedule the workers.
/// Every wait here ends with what it waits for, so only a hang takes this long.
pub(crate) const PATIENCE: Duration = Duration::from_secs(120);

#[derive(Clone, Copy)]
enum Feed {
    Moving,
    UltraHd,
    Static,
    Silent,
    Resize,
    Lost,
    StartFailure,
}

struct Synthetic {
    feed: Feed,
    count: u32,
    dropped: Arc<AtomicBool>,
}

impl Synthetic {
    fn new(feed: Feed, dropped: Arc<AtomicBool>) -> Self {
        Self {
            feed,
            count: 0,
            dropped,
        }
    }
}

impl Source for Synthetic {
    fn size(&self) -> Size {
        if matches!(self.feed, Feed::UltraHd) {
            return Size {
                width: 3840,
                height: 2160,
            };
        }
        Size {
            width: 160,
            height: 96,
        }
    }
    fn start(&mut self) -> Result<()> {
        ensure!(
            !matches!(self.feed, Feed::StartFailure),
            "Synthetic start failure."
        );
        Ok(())
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            !matches!(self.feed, Feed::Lost) || self.count < 2,
            "Target lost."
        );
        Ok(())
    }
    fn next(&mut self, wait: Duration, mut output: Size) -> Result<Option<Frame>> {
        if matches!(self.feed, Feed::Silent)
            || (matches!(self.feed, Feed::Static) && self.count > 0)
        {
            thread::sleep(wait);
            return Ok(None);
        }
        self.count += 1;
        if matches!(self.feed, Feed::Resize) && self.count == 2 {
            output.width -= 2;
        }
        if matches!(self.feed, Feed::UltraHd) {
            let source = self.size();
            let red = [0_u8, self.count as u8, 255, 255].repeat(source.width);
            let blue = [255_u8, 0, 0, 255].repeat(source.width);
            return Ok(Some(Frame::from_rows(source, output, |y| {
                if y < source.height / 2 { &red } else { &blue }
            })?));
        }
        let row = [0, self.count as u8, 255, 255].repeat(output.width);
        Ok(Some(Frame::from_rows(output, output, |_| &row)?))
    }
}

impl Drop for Synthetic {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Release);
    }
}

fn start(folder: &Path, action: Action, feed: Feed) -> Result<(Job, Arc<AtomicBool>)> {
    let dropped = Arc::new(AtomicBool::new(false));
    let signal = dropped.clone();
    let job = Job::spawn(folder, action, move || Ok(Synthetic::new(feed, signal)))?;
    Ok((job, dropped))
}

impl Job {
    /// For desktop lifecycle tests, keep a still waiting or a clip recording.
    pub(crate) fn synthetic(folder: &Path, action: Action) -> Result<Self> {
        // Recording begins when the first frame enters the queue. The encoder
        // buffers that frame until a second timestamp arrives. Exercise closing
        // an ongoing video, independent of how fast the first UI frame runs.
        let (feed, ready, min_frames) = match action {
            Action::Screenshot => (Feed::Silent, Phase::Waiting, 0),
            Action::Video { .. } => (Feed::Moving, Phase::Recording, 4),
        };
        let (mut job, _) = start(folder, action, feed)?;
        let deadline = Instant::now() + PATIENCE;
        loop {
            let status = job.status();
            if status.phase == ready && status.frames >= min_frames {
                return Ok(job);
            }
            if let Some(result) = job.poll() {
                result?;
                anyhow::bail!("Synthetic capture completed before it could be stopped.");
            }
            ensure!(
                Instant::now() < deadline,
                "Synthetic capture hangs at {status:?}."
            );
            thread::sleep(Duration::from_millis(4));
        }
    }

    /// Return an unpolled error that is already waiting on the next UI frame.
    pub(crate) fn failed_video(folder: &Path) -> Result<Self> {
        let (job, _) = start(folder, Action::Video { seconds: 1 }, Feed::StartFailure)?;
        let deadline = Instant::now() + PATIENCE;
        while !job.worker.as_ref().unwrap().is_finished() {
            ensure!(
                Instant::now() < deadline,
                "Synthetic failure hangs at {:?}.",
                job.status()
            );
            thread::sleep(Duration::from_millis(4));
        }
        Ok(job)
    }
}

fn wait(job: &mut Job, step: impl Fn(&Job)) -> Completion {
    let deadline = Instant::now() + job.status().action.limit() + PATIENCE;
    loop {
        step(job);
        if let Some(result) = job.poll() {
            assert!(
                job.poll().is_none(),
                "Results must be delivered exactly once."
            );
            return result;
        }
        ensure!(
            Instant::now() < deadline,
            "Worker hangs at {:?}.",
            job.status()
        );
        thread::sleep(Duration::from_millis(4));
    }
}

fn empty(folder: &Path) {
    assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
}

#[test]
#[ignore = "release-mode check of 4K PNG and 4K to 1080p encoding with synthetic frames"]
fn synthetic_4k() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut shot, _) = start(dir.path(), Action::Screenshot, Feed::UltraHd)?;
    let png = wait(&mut shot, |_| {})?.unwrap();
    assert_eq!(png.dimensions, [3840, 2160]);
    let bytes = fs::read(png.path)?;
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info()?;
    let mut image = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut image)?;
    assert_eq!((info.width, info.height), (3840, 2160));
    assert_eq!(image[..3], [255, 1, 0]);
    assert_eq!(image[image.len() - 3..], [0, 0, 255]);
    drop(image);
    let (mut job, _) = start(dir.path(), Action::Video { seconds: 2 }, Feed::UltraHd)?;
    let saved = wait(&mut job, |_| {})?.unwrap();
    assert_eq!(saved.dimensions, [1920, 1080]);
    assert!((2..=2 * FPS).contains(&saved.frames));
    let decoded = movie::tests::decode(&saved.path, Size::checked(1920, 1080)?)?;
    assert_eq!(decoded.len(), saved.frames as usize);
    let (timestamp, duration, ..) = decoded.last().unwrap();
    assert!((timestamp + duration - 20_000_000).abs() <= 10_000);
    assert!(
        decoded
            .iter()
            .all(|&(_, _, top, bottom)| top.saturating_sub(bottom) > 20)
    );
    eprintln!(
        "4K input · {}/60 decoded frames in 2 seconds · {} bytes",
        saved.frames,
        fs::metadata(saved.path)?.len()
    );
    Ok(())
}

#[test]
#[ignore = "one minute of synthetic input to exercise the maximum clip length"]
fn maximum_clip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let action = Action::Video {
        seconds: MAX_SECONDS,
    };
    let (mut job, dropped) = start(dir.path(), action, Feed::Moving)?;
    let saved = wait(&mut job, |_| {})?.unwrap();
    assert!(dropped.load(Ordering::Acquire));
    assert_eq!(job.status().elapsed, action.limit());
    assert!((2..=MAX_SECONDS * FPS).contains(&saved.frames));
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    let bytes = fs::metadata(&saved.path)?.len();
    assert!((1..=output::MAX_BYTES).contains(&bytes));
    let decoded = movie::tests::decode(&saved.path, Size::checked(160, 96)?)?;
    assert_eq!(decoded.len(), saved.frames as usize);
    assert_eq!(decoded[0].0, 0);
    assert!(decoded.windows(2).all(|p| p[0].0 < p[1].0));
    let (at, length, ..) = decoded.last().unwrap();
    let expected = i64::from(MAX_SECONDS) * 10_000_000;
    assert!((at + length - expected).abs() <= 10_000);
    eprintln!(
        "{MAX_SECONDS} s automatic stop · {} decoded frames · {bytes} bytes",
        saved.frames
    );
    Ok(())
}

#[test]
fn screenshot_is_one_frame_even_on_a_continuous_feed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut job, dropped) = start(dir.path(), Action::Screenshot, Feed::Moving)?;
    let saved = wait(&mut job, |_| {})?.unwrap();
    assert!(dropped.load(Ordering::Acquire));
    assert_eq!((saved.frames, saved.dimensions), (1, [160, 96]));
    assert_eq!(saved.path.parent(), Some(dir.path()));
    let name = saved.path.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("RustCapX-") && name.ends_with(".png"));
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    let bytes = fs::read(saved.path)?;
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    Ok(())
}

#[test]
fn deadline_does_not_depend_on_ui_polling_or_new_frames() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut job, dropped) = start(dir.path(), Action::Video { seconds: 1 }, Feed::Static)?;
    let deadline = Instant::now() + PATIENCE;
    // Deliberately avoid Job::poll until the source has closed on its own.
    while !dropped.load(Ordering::Acquire) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(15));
    }
    assert!(dropped.load(Ordering::Acquire));
    let saved = wait(&mut job, |_| {})?.unwrap();
    assert_eq!(job.status().elapsed, Duration::from_secs(1));
    assert_eq!(saved.frames, 1);
    let decoded = movie::tests::decode(&saved.path, Size::checked(160, 96)?)?;
    assert_eq!(decoded.len(), 1);
    assert_eq!((decoded[0].0, decoded[0].1), (0, 10_000_000));
    Ok(())
}

#[test]
fn stopping_after_the_first_queued_frame_produces_a_decodable_clip() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let (mut job, _) = start(folder.path(), Action::Video { seconds: 10 }, Feed::Static)?;
    let saved = wait(&mut job, |job| {
        if job.status().frames == 1 {
            job.stop();
        }
    })?
    .expect("the first queued frame must be finalized");
    assert_eq!(saved.frames, 1);
    let decoded = movie::tests::decode(&saved.path, Size::checked(160, 96)?)?;
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].0, 0);
    assert!(decoded[0].1 > 0);
    Ok(())
}

#[test]
fn stop_finishes_early_and_discard_never_publishes() -> Result<()> {
    for discard in [false, true] {
        let dir = tempfile::tempdir()?;
        let (mut job, dropped) = start(dir.path(), Action::Video { seconds: 10 }, Feed::Moving)?;
        let saved = wait(&mut job, |job| {
            if job.status().frames >= 4 {
                if discard {
                    job.discard();
                } else {
                    job.stop();
                }
            }
        })?;
        assert!(dropped.load(Ordering::Acquire));
        assert!(job.status().elapsed < Duration::from_secs(10));
        if discard {
            assert!(saved.is_none());
            empty(dir.path());
        } else {
            let saved = saved.unwrap();
            assert_eq!(fs::read_dir(dir.path())?.count(), 1);
            assert!(saved.frames >= 4 && saved.frames <= FPS * 10);
            let decoded = movie::tests::decode(&saved.path, Size::checked(160, 96)?)?;
            assert_eq!(decoded.len(), saved.frames as usize);
            let (timestamp, duration, ..) = decoded.last().unwrap();
            let expected = (job.status().elapsed.as_nanos() / 100) as i64;
            assert!((timestamp + duration - expected).abs() <= 10_000);
        }
    }
    Ok(())
}

#[test]
fn stop_before_first_frame_and_drop_are_clean() -> Result<()> {
    for drop_job in [false, true] {
        let dir = tempfile::tempdir()?;
        let (mut job, dropped) = start(dir.path(), Action::Video { seconds: 10 }, Feed::Silent)?;
        let deadline = Instant::now() + PATIENCE;
        while job.status().phase == Phase::Preparing && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(4));
        }
        assert_eq!(job.status().phase, Phase::Waiting);
        if drop_job {
            drop(job);
        } else {
            job.stop();
            assert!(wait(&mut job, |_| {})?.is_none());
        }
        assert!(dropped.load(Ordering::Acquire));
        empty(dir.path());
    }
    Ok(())
}

#[test]
fn lost_target_resize_and_failed_start_remove_the_pending_file() -> Result<()> {
    for feed in [Feed::Lost, Feed::Resize, Feed::StartFailure] {
        let dir = tempfile::tempdir()?;
        let (mut job, dropped) = start(dir.path(), Action::Video { seconds: 3 }, feed)?;
        assert!(wait(&mut job, |_| {}).is_err());
        assert!(dropped.load(Ordering::Acquire));
        empty(dir.path());
    }
    Ok(())
}

#[test]
fn invalid_limits_and_destinations_are_rejected_before_preparing_a_source() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for seconds in [0, MAX_SECONDS + 1, u32::MAX] {
        assert!(start(dir.path(), Action::Video { seconds }, Feed::Moving).is_err());
    }
    let missing = dir.path().join("missing");
    let mut job = Job::spawn::<Synthetic>(&missing, Action::Screenshot, || {
        panic!("A source must not be prepared for an invalid destination.")
    })?;
    let result = wait(&mut job, |_| {});
    assert!(
        result
            .err()
            .unwrap()
            .to_string()
            .contains("existing destination")
    );
    empty(dir.path());
    Ok(())
}

#[test]
fn a_missing_frame_times_out_without_publishing() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut job, dropped) = start(dir.path(), Action::Video { seconds: 1 }, Feed::Silent)?;
    let result = wait(&mut job, |_| {});
    assert!(result.err().unwrap().to_string().contains("No frame"));
    assert!(dropped.load(Ordering::Acquire));
    empty(dir.path());
    Ok(())
}

#[test]
fn discard_wins_until_a_single_atomic_publish_decision() {
    let signal = Control::new(Action::Screenshot);
    signal.finish();
    signal.discard();
    assert!(!signal.publish() && signal.discarded());
    let signal = Control::new(Action::Screenshot);
    signal.finish();
    assert!(signal.publish());
    signal.discard();
    assert!(!signal.discarded() && !signal.publish());
}

#[test]
fn automatic_limit_also_caps_frame_count_on_an_unthrottled_source() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut job, _) = start(dir.path(), Action::Video { seconds: 1 }, Feed::Moving)?;
    let saved = wait(&mut job, |_| {})?.unwrap();
    assert!(saved.frames > 1 && saved.frames <= FPS);
    assert_eq!(job.status().elapsed, Duration::from_secs(1));
    let decoded = movie::tests::decode(&saved.path, Size::checked(160, 96)?)?;
    let (timestamp, duration, ..) = decoded.last().unwrap();
    assert!((timestamp + duration - 10_000_000).abs() <= 10_000);
    Ok(())
}
