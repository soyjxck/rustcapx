//! The capture clock never waits for an encoder or the desktop's repaint loop.
//! One queued frame is enough. Under load drop frames and preserve wall time.
use super::{
    Action, Completion, Control, FIRST_FRAME, FPS, Saved,
    capture::Source,
    frames::{Frame, Size},
    movie::Movie,
    output::Output,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::File,
    path::Path,
    sync::mpsc::{self, Receiver, TrySendError},
    thread,
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(16);

pub(super) fn run<S: Source>(
    folder: &Path,
    control: &Control,
    prepare: impl FnOnce() -> Result<S>,
) -> Completion {
    if control.lock().stopped.is_some() {
        return Ok(None);
    }
    let extension = match control.action {
        Action::Screenshot => "png",
        Action::Video { .. } => "mp4",
    };
    let out = Output::create(folder, extension)?;
    if control.lock().stopped.is_some() {
        return Ok(None);
    }
    let source = prepare()?;
    let size = match control.action {
        Action::Screenshot => {
            let size = source.size();
            let mut still = None;
            acquire(
                source,
                size,
                control,
                || true,
                |_, frame| {
                    still = Some(frame);
                    Ok(true)
                },
            )?;
            let Some(frame) = still else { return Ok(None) };
            // The WGC session has already closed.
            frame
                .png(out.file(), || control.discarded())
                .context("Cannot encode or write the screenshot.")?;
            size
        }
        Action::Video { .. } => {
            let size = source.size().video()?;
            if !record(source, size, control, out.file().try_clone()?)? {
                return Ok(None);
            }
            size
        }
    };
    if control.discarded() {
        return Ok(None);
    }
    out.sync()?;
    if !control.publish() {
        return Ok(None);
    }
    Ok(Some(Saved {
        path: out.publish()?,
        frames: control.status().frames,
        dimensions: [size.width, size.height],
    }))
}

enum Packet {
    Frame(Duration, Frame),
    End(Duration),
}

fn record(source: impl Source, size: Size, control: &Control, file: File) -> Result<bool> {
    thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel(1);
        let (ready, initialized) = mpsc::sync_channel(0);
        let encoder = thread::Builder::new()
            .name("mp4-encoder".into())
            .spawn_scoped(scope, move || {
                let movie = Movie::open(file, size)?;
                if ready.send(()).is_err() {
                    return Ok(());
                }
                encode(movie, control, rx)
            })
            .context("Cannot start the video encoder.")?;

        // Check that a native H.264 writer is available before requesting any pixels.
        let result = if initialized.recv().is_ok() {
            acquire(
                source,
                size,
                control,
                || !encoder.is_finished(),
                |at, frame| match tx.try_send(Packet::Frame(at, frame)) {
                    Ok(()) => Ok(true),
                    Err(TrySendError::Full(_)) => Ok(false),
                    Err(TrySendError::Disconnected(_)) => bail!("The encoder stopped."),
                },
            )
        } else {
            drop(source);
            Ok(None)
        };
        // The source is gone on every branch, including failure and cancellation.
        // Only now may the capture thread wait for pending output or finalization.
        let sent = if let Ok(Some(end)) = &result {
            tx.send(Packet::End(*end)).is_ok()
        } else {
            false
        };
        drop(tx);
        encoder
            .join()
            .map_err(|_| anyhow::anyhow!("The video encoder stopped unexpectedly."))??;
        let captured = result?.is_some();
        ensure!(
            !captured || sent || control.discarded(),
            "The clip was not finalized."
        );
        Ok(captured && sent && !control.discarded())
    })
}

fn encode(mut movie: Movie, control: &Control, rx: Receiver<Packet>) -> Result<()> {
    let mut previous = None;
    while let Ok(packet) = rx.recv() {
        if control.discarded() {
            return Ok(());
        }
        let until = match &packet {
            Packet::Frame(at, _) | Packet::End(at) => *at,
        };
        if let Some((at, frame)) = previous.take() {
            movie.write(&frame, at, until)?;
        }
        match packet {
            Packet::Frame(at, frame) => previous = Some((at, frame)),
            Packet::End(_) => return movie.finish(),
        }
    }
    // The source failed or was cancelled. An unfinished stream is never published.
    Ok(())
}

fn acquire(
    mut source: impl Source,
    output: Size,
    control: &Control,
    encoder_ok: impl Fn() -> bool,
    mut submit: impl FnMut(Duration, Frame) -> Result<bool>,
) -> Result<Option<Duration>> {
    let start = Instant::now();
    if !control.begin(start) {
        return Ok(None);
    }
    let limit = control.action.limit();
    let deadline = start + limit;
    let first_deadline = (start + FIRST_FRAME).min(deadline);
    let mut due = start;
    let mut last = None;
    source.start()?;
    loop {
        let stop = control.lock().stopped;
        let now = Instant::now();
        if stop.is_some() || now >= deadline {
            if last.is_none() && stop.is_none() {
                bail!("No frame arrived. Restore the window and try again.");
            }
            break;
        }
        ensure!(encoder_ok(), "The video encoder stopped.");
        if last.is_none() && now >= first_deadline {
            bail!("No frame arrived. Restore the window and try again.");
        }
        source.validate()?;
        if now < due {
            thread::sleep((due - now).min(POLL).min(deadline - now));
            continue;
        }
        let wait_until = if last.is_none() {
            first_deadline
        } else {
            deadline
        };
        let Some(frame) = source.next((wait_until - now).min(POLL), output)? else {
            continue;
        };
        let received = Instant::now();
        if control.lock().stopped.is_some() || received >= wait_until {
            if last.is_none() && control.lock().stopped.is_none() {
                bail!("No frame arrived. Restore the window and try again.");
            }
            break;
        }
        source.validate()?;
        ensure!(
            frame.size == output,
            "Window dimensions changed. Capture discarded."
        );
        let elapsed = received - start;
        let timestamp = if last.is_none() {
            Duration::ZERO
        } else {
            elapsed
        };
        if submit(timestamp, frame)? {
            last = Some(timestamp);
            control.frame();
        }
        if control.action == Action::Screenshot {
            break;
        }
        // At most one submission per slot. Round upward from a common origin
        // instead of accumulating a truncated 33 ms period.
        let slot = elapsed.as_nanos() * u128::from(FPS) / 1_000_000_000;
        let next = ((slot + 1) * 1_000_000_000).div_ceil(u128::from(FPS));
        due = start + Duration::from_nanos(next as u64);
    }
    control.finish();
    if control.discarded() {
        return Ok(None);
    }
    let Some(last) = last else { return Ok(None) };
    source.validate()?;
    let end = control
        .status()
        .elapsed
        .max(last + Duration::from_nanos(100))
        .min(limit);
    Ok(Some(end))
}
