//! Live readings in a text file for an OBS text source that reads from a file, without a network
//! service. Nothing is written until the user opts in and the caller creates a [`Feed`].
//! [`Stats`] carries numbers only, so no name, path or time of day can reach the contents.

use anyhow::{Context, Result, ensure};
use chrono::Local;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::Builder;

/// The file's text before the first and after the last reading.
const NEUTRAL: &str = "No live data";
/// At most four updates per second.
const MIN_INTERVAL: Duration = Duration::from_millis(250);
/// Windows does not replace a file while a reader such as OBS has it open, which takes a few
/// milliseconds. All attempts together wait 40 ms.
const ATTEMPTS: u32 = 5;
const RETRY_DELAY: Duration = Duration::from_millis(10);

/// A missing or non-finite reading shows as a placeholder.
#[derive(Default, Clone, Debug)]
pub struct Stats {
    pub fps: Option<f64>,
    /// 1% percentile in FPS.
    pub p1: Option<f64>,
    pub frame_ms: Option<f64>,
    pub gpu_w: Option<f64>,
    pub gpu_c: Option<f64>,
    pub gpu_pct: Option<f64>,
    pub cpu_pct: Option<f64>,
    pub elapsed_s: f64,
}

/// A text file of its own for one opted-in session. Dropping the feed clears its readings as well,
/// but only [`Feed::finish`] can report that this failed. A process that is killed or exits without
/// dropping the feed leaves the last readings in the file.
#[derive(Debug)]
pub struct Feed {
    directory: PathBuf,
    path: PathBuf,
    /// What the feed wrote last. If the file holds anything else, it is left alone.
    text: String,
    last_attempt: Option<Instant>,
    locked_since: Option<Instant>,
    finished: bool,
}

impl Feed {
    /// Creates a new file with a unique name and the neutral label. The directory has to exist. The
    /// file stays there after the feed ends, because the OBS source refers to it.
    pub fn create(directory: &Path) -> Result<Self> {
        let directory =
            std::path::absolute(directory).context("Invalid folder for the OBS text file")?;
        let path = create_file(&directory).context("Cannot create the OBS text file")?;
        Ok(Self {
            directory,
            path,
            text: NEUTRAL.to_owned(),
            last_attempt: None,
            locked_since: None,
            finished: false,
        })
    }

    /// The file to choose in the OBS text source.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Shows the readings. A call within 250 ms of the previous update is skipped, so this may be
    /// called as often as readings arrive. After an error, a later call tries again.
    pub fn publish(&mut self, stats: &Stats) -> Result<()> {
        self.publish_at(stats, Instant::now())
    }

    /// For a UI that polls continuously, defer a busy writer to the next tick.
    /// A reader can deny replacement briefly on Windows. Keep its original path
    /// through a short lock and report a sustained lock or other errors.
    pub fn publish_live(&mut self, stats: &Stats) -> Result<()> {
        self.live_at(stats, Instant::now())
    }

    fn live_at(&mut self, stats: &Stats, now: Instant) -> Result<()> {
        ensure!(!self.finished, "The OBS text feed has ended");
        if self
            .last_attempt
            .is_some_and(|last| now.duration_since(last) < MIN_INTERVAL)
        {
            return Ok(());
        }
        self.last_attempt = Some(now);
        let text = render(stats);
        if text != self.text {
            if let Err(error) = self.replace(&text) {
                if in_use(&error)
                    && now.duration_since(*self.locked_since.get_or_insert(now))
                        < Duration::from_secs(5)
                {
                    return Ok(());
                }
                return Err(error).context("Cannot update the OBS text file");
            }
            self.text = text;
        }
        self.locked_since = None;
        Ok(())
    }

    /// Clear the last live readings between recordings without breaking OBS's source path.
    pub fn pause(&mut self) -> Result<()> {
        ensure!(!self.finished, "The OBS text feed has ended");
        self.last_attempt = None;
        self.locked_since = None;
        self.write(NEUTRAL)
    }

    fn publish_at(&mut self, stats: &Stats, now: Instant) -> Result<()> {
        ensure!(!self.finished, "The OBS text feed has ended");
        if self
            .last_attempt
            .is_some_and(|last| now.duration_since(last) < MIN_INTERVAL)
        {
            return Ok(());
        }
        self.last_attempt = Some(now);
        self.write(&render(stats))
    }

    /// Replaces the last readings with the neutral label at once and ends the feed. After an error
    /// it may be called again.
    pub fn finish(&mut self) -> Result<()> {
        self.finished = true;
        self.write(NEUTRAL)
    }

    fn write(&mut self, text: &str) -> Result<()> {
        if text == self.text {
            return Ok(());
        }
        let mut attempt = 1;
        while let Err(error) = self.replace(text) {
            if attempt == ATTEMPTS || !in_use(&error) {
                return Err(error).context("Cannot update the OBS text file");
            }
            attempt += 1;
            thread::sleep(RETRY_DELAY);
        }
        self.text = text.to_owned();
        Ok(())
    }

    /// Renames a complete temporary file over the feed's file, so a reader finds either the old or
    /// the new text. It is not flushed to disk: readers do not need that, and the disk load would
    /// disturb the game being measured.
    fn replace(&self, text: &str) -> io::Result<()> {
        let mut current = Vec::with_capacity(self.text.len() + 1);
        fs::File::open(&self.path)?
            .take(self.text.len() as u64 + 1)
            .read_to_end(&mut current)?;
        if current != self.text.as_bytes() {
            return Err(io::Error::other("another program changed it"));
        }
        let mut staged = Builder::new()
            .prefix(".rustcapx-obs-")
            .suffix(".tmp")
            .tempfile_in(&self.directory)?;
        staged.write_all(text.as_bytes())?;
        // Closed first, so no reader meets a file that is still open for writing.
        staged.into_temp_path().persist(&self.path)?;
        Ok(())
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// The time in the name shows which file is the newest, its random part keeps it unique. An existing
/// file is never opened.
fn create_file(directory: &Path) -> io::Result<PathBuf> {
    let prefix = format!("RustCapX-OBS-{}-", Local::now().format("%Y%m%d-%H%M%S"));
    let mut file = Builder::new()
        .prefix(&prefix)
        .suffix(".txt")
        .tempfile_in(directory)?;
    file.write_all(NEUTRAL.as_bytes())?;
    Ok(file.into_temp_path().keep()?)
}

/// ERROR_ACCESS_DENIED or ERROR_SHARING_VIOLATION, which Windows returns for a file that is open.
fn in_use(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32))
}

/// Every line is always there, so the text keeps its place in the scene when a reading is missing.
fn render(stats: &Stats) -> String {
    let seconds = if stats.elapsed_s.is_finite() {
        stats.elapsed_s as u64
    } else {
        0
    };
    format!(
        "FPS {} | P1 {} | {} ms\nGPU {}% | {} °C | {} W\nCPU {}%\nTime {}:{:02}:{:02}",
        number(stats.fps, 0),
        number(stats.p1, 0),
        number(stats.frame_ms, 1),
        number(stats.gpu_pct, 0),
        number(stats.gpu_c, 0),
        number(stats.gpu_w, 0),
        number(stats.cpu_pct, 0),
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
    )
}

fn number(value: Option<f64>, decimals: usize) -> String {
    match value {
        Some(value) if value.is_finite() => format!("{value:.decimals$}"),
        _ => "--".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "FPS 143 | P1 118 | 7.0 ms\nGPU 98% | 64 °C | 287 W\nCPU 41%\nTime 1:02:05";

    fn stats() -> Stats {
        Stats {
            fps: Some(143.4),
            p1: Some(117.6),
            frame_ms: Some(6.97),
            gpu_w: Some(286.6),
            gpu_c: Some(63.8),
            gpu_pct: Some(98.2),
            cpu_pct: Some(41.4),
            elapsed_s: 3725.9,
        }
    }

    fn read(feed: &Feed) -> String {
        fs::read_to_string(feed.path()).unwrap()
    }

    #[test]
    fn pausing_clears_the_file_and_a_new_capture_reuses_the_source() {
        let dir = tempfile::tempdir().unwrap();
        let mut feed = Feed::create(dir.path()).unwrap();
        let path = feed.path().to_owned();
        feed.publish(&stats()).unwrap();
        feed.pause().unwrap();
        assert_eq!(read(&feed), NEUTRAL);
        feed.publish(&stats()).unwrap();
        assert_eq!(feed.path(), path);
        assert_eq!(read(&feed), TEXT);
        feed.finish().unwrap();
        assert!(feed.pause().is_err());
        assert_eq!(file_count(dir.path()), 1);
    }

    fn file_count(directory: &Path) -> usize {
        fs::read_dir(directory).unwrap().count()
    }

    #[test]
    fn creates_a_new_neutral_file_beside_existing_ones() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("RustCapX-OBS.txt");
        fs::write(&existing, "mine").unwrap();

        let first = Feed::create(dir.path()).unwrap();
        let second = Feed::create(dir.path()).unwrap();

        assert_ne!(first.path(), second.path());
        for feed in [&first, &second] {
            assert_eq!(feed.path().parent(), Some(dir.path()));
            assert_eq!(read(feed), NEUTRAL);
        }
        assert_eq!(fs::read_to_string(&existing).unwrap(), "mine");
    }

    #[test]
    fn a_missing_directory_is_an_error_and_is_not_created() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        assert!(Feed::create(&missing).is_err());
        assert!(!missing.exists());
    }

    #[test]
    fn missing_and_invalid_readings_show_placeholders() {
        let empty = "FPS -- | P1 -- | -- ms\nGPU --% | -- °C | -- W\nCPU --%\nTime 0:00:00";
        assert_eq!(render(&Stats::default()), empty);
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let stats = Stats {
                fps: Some(invalid),
                gpu_c: Some(invalid),
                elapsed_s: invalid,
                ..Stats::default()
            };
            assert_eq!(render(&stats), empty);
        }
    }

    #[test]
    fn updates_at_most_four_times_per_second() {
        let dir = tempfile::tempdir().unwrap();
        let mut feed = Feed::create(dir.path()).unwrap();
        let start = Instant::now();
        let mut updates = 0;
        // Two seconds of a caller at 100 Hz whose reading changes with every call.
        for call in 0..200_u32 {
            let before = read(&feed);
            let stats = Stats {
                fps: Some(f64::from(call)),
                ..Stats::default()
            };
            feed.publish_at(&stats, start + Duration::from_millis(10) * call)
                .unwrap();
            updates += u32::from(read(&feed) != before);
        }
        assert_eq!(updates, 8);
        assert_eq!(file_count(dir.path()), 1);
    }

    #[test]
    fn finish_shows_the_neutral_label_at_once_and_ends_the_feed() {
        let dir = tempfile::tempdir().unwrap();
        let mut feed = Feed::create(dir.path()).unwrap();
        feed.publish(&stats()).unwrap();
        assert_eq!(read(&feed), TEXT);

        feed.finish().unwrap();
        assert_eq!(read(&feed), NEUTRAL);

        feed.finish().unwrap();
        assert!(feed.publish(&stats()).is_err());
        assert_eq!(read(&feed), NEUTRAL);
    }

    #[test]
    fn dropping_the_feed_clears_its_readings() {
        let dir = tempfile::tempdir().unwrap();
        let mut feed = Feed::create(dir.path()).unwrap();
        feed.publish(&stats()).unwrap();
        let path = feed.path().to_owned();
        drop(feed);
        assert_eq!(fs::read_to_string(path).unwrap(), NEUTRAL);
    }

    #[test]
    fn a_file_another_program_changed_or_removed_stays_that_way() {
        let dir = tempfile::tempdir().unwrap();
        let mut feed = Feed::create(dir.path()).unwrap();
        let start = Instant::now();
        feed.publish_at(&stats(), start).unwrap();

        fs::write(feed.path(), "mine").unwrap();
        assert!(
            feed.publish_at(&Stats::default(), start + MIN_INTERVAL)
                .is_err()
        );
        assert!(feed.finish().is_err());
        assert_eq!(read(&feed), "mine");

        fs::remove_file(feed.path()).unwrap();
        assert!(feed.finish().is_err());
        assert_eq!(file_count(dir.path()), 0);
    }

    /// The C runtime opens files without sharing their deletion, which blocks a replacement.
    #[cfg(windows)]
    #[test]
    fn live_updates_tolerate_a_short_lock_without_losing_the_obs_source() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let mut feed = Feed::create(dir.path()).unwrap();
        let original = feed.path().to_path_buf();
        let lock = || {
            fs::OpenOptions::new()
                .read(true)
                .share_mode(3)
                .open(&original)
                .unwrap()
        };
        let reader = lock();
        let start = Instant::now();
        feed.live_at(&stats(), start).unwrap();
        feed.live_at(&stats(), start + Duration::from_millis(5))
            .unwrap();
        assert_eq!(read(&feed), NEUTRAL);
        drop(reader);
        feed.live_at(&stats(), start + MIN_INTERVAL).unwrap();
        assert_eq!(fs::read_to_string(&original).unwrap(), TEXT);
        feed.pause().unwrap();
        let _reader = lock();
        feed.live_at(&stats(), start + Duration::from_secs(6))
            .unwrap();
        assert!(
            feed.live_at(&stats(), start + Duration::from_secs(11))
                .is_err()
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_blocked_update_keeps_the_old_text_and_a_later_one_succeeds() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ_WRITE: u32 = 0x1 | 0x2;

        let dir = tempfile::tempdir().unwrap();
        let mut feed = Feed::create(dir.path()).unwrap();
        let start = Instant::now();
        let reader = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ_WRITE)
            .open(feed.path())
            .unwrap();
        assert!(feed.publish_at(&stats(), start).is_err());
        assert_eq!(read(&feed), NEUTRAL);
        assert_eq!(file_count(dir.path()), 1);

        drop(reader);
        feed.publish_at(&stats(), start + MIN_INTERVAL).unwrap();
        assert_eq!(read(&feed), TEXT);
    }
}
