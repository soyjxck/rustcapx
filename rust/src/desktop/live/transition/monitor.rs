//! A manual native monitor can try a specifically approved console once. A
//! quiet preview by itself is insufficient. The worker must drain cleanly.
use super::*;
use crate::native_capture::NoNativeEvents;
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read};

#[cfg(test)]
mod tests;

const WAIT: Duration = Duration::from_secs(4);
const MAX_IMAGE: u64 = 32 * 1024 * 1024;

/// A per-session grant. A change of executable requires a new approval,
/// even when the new program was placed at exactly the same path.
pub(in crate::desktop::live) struct ApprovedConsole {
    path: PathBuf,
    digest: [u8; 32],
}

impl ApprovedConsole {
    fn inspect(path: &Path) -> Result<(Self, File)> {
        console_path(path)?;
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ,
            };
            for component in path.ancestors() {
                ensure!(
                    std::fs::symlink_metadata(component)?.file_attributes()
                        & FILE_ATTRIBUTE_REPARSE_POINT
                        == 0,
                    "Choose a PresentMon path without links or junctions."
                );
            }
            options.share_mode(FILE_SHARE_READ);
        }
        let file = options.open(path)?;
        let len = file.metadata()?.len();
        ensure!(
            (1..=MAX_IMAGE).contains(&len),
            "Expected a PresentMon console up to 32 MiB."
        );
        let mut hash = Sha256::new();
        let copied = std::io::copy(&mut (&file).take(len + 1), &mut hash)?;
        ensure!(copied == len, "The console changed while being checked.");
        Ok((
            Self {
                path: path.to_owned(),
                digest: hash.finalize().into(),
            },
            file,
        ))
    }

    fn lock(&self) -> Result<File> {
        let (current, file) = Self::inspect(&self.path)?;
        ensure!(
            self.digest == current.digest,
            "The selected PresentMon program changed. Review it and enable fallback again."
        );
        Ok(file)
    }
}

/// Keep the original process handle alive through console startup, so a
/// newly launched process cannot inherit the PID in the gap between traces.
pub(in crate::desktop::live) struct NativeProbe {
    alive: Box<dyn Fn() -> bool + Send>,
    draining: bool,
}

impl NativeProbe {
    pub(in crate::desktop::live) fn new(plan: &Plan) -> Option<Self> {
        if plan.source != Source::Native
            || !plan.monitor_only
            || plan.path.is_none()
            || plan.duration <= WAIT
        {
            return None;
        }
        #[cfg(all(windows, not(test)))]
        {
            let alive = crate::native_capture::pin_target(plan.pid).ok()?;
            Some(Self {
                alive: Box::new(alive),
                draining: false,
            })
        }
        // Tests never open processes. Other platforms cannot use native ETW.
        #[cfg(any(not(windows), test))]
        None
    }

    pub(in crate::desktop::live) fn draining(&self) -> bool {
        self.draining
    }
}

impl Plan {
    fn use_approved_console(&mut self, path: PathBuf) {
        self.source = Source::PresentMon;
        self.path = Some(path);
        self.on_approval = true;
        // Native monitoring never granted permission to track PC input.
        self.pc_latency = false;
    }
}

impl Live {
    pub(in crate::desktop::live) fn revoke_unselected(&mut self, prefs: &Preferences) {
        if self
            .native_retry
            .as_ref()
            .is_some_and(|grant| Some(&grant.path) != prefs.presentmon.as_ref())
        {
            self.native_retry = None;
        }
    }

    pub(in crate::desktop::live) fn monitor_console(&self, prefs: &Preferences) -> Option<PathBuf> {
        match prefs.source {
            Source::PresentMon => prefs.presentmon.clone(),
            Source::Native if self.monitor_only => self.approved_path(prefs),
            _ => None,
        }
    }

    pub(in crate::desktop::live) fn enable_monitor_retry(
        &self,
        plan: &mut Plan,
        prefs: &Preferences,
    ) {
        if plan.source == Source::Native && plan.monitor_only {
            plan.path = self.approved_path(prefs);
        }
    }

    fn approved_path(&self, prefs: &Preferences) -> Option<PathBuf> {
        let grant = self.native_retry.as_ref()?;
        (Some(&grant.path) == prefs.presentmon.as_ref()).then(|| grant.path.clone())
    }

    /// The monitor ended before it could try the approved console, and its trace
    /// stayed silent. A native recording would stay just as empty.
    pub(in crate::desktop::live) fn record_with_approved_console(
        &self,
        plan: &mut Plan,
        prefs: &Preferences,
    ) {
        if plan.source == Source::Native
            && let Some(path) = self.approved_path(prefs)
        {
            plan.use_approved_console(path);
        }
    }

    /// Returns the checked file, which cannot change as long as it stays open.
    pub(in crate::desktop::live) fn approved_console(&mut self) -> Result<File> {
        let grant = self
            .native_retry
            .as_ref()
            .context("PresentMon approval expired.")?;
        grant.lock().map_err(|error| {
            self.native_retry = None;
            error.context("PresentMon fallback cancelled.")
        })
    }

    pub(in crate::desktop::live) fn probe_native_monitor(&mut self) {
        let Some(active) = &mut self.active else {
            return;
        };
        let Some(probe) = &mut active.probe else {
            return;
        };
        let elapsed = active.began.elapsed();
        if probe.draining() || elapsed < WAIT {
            return;
        }
        // Inspect at most once. Once a native event arrived, a later pause
        // or loading screen can never cause a switch.
        if !active.stopping
            && !active.automatic
            && self.handoff.is_none()
            && self.repeat.is_none()
            && elapsed < active.plan.duration
            && self
                .native_retry
                .as_ref()
                .is_some_and(|g| Some(&g.path) == active.plan.path.as_ref())
            && let Backend::Live(ActiveCapture::Native(native, _)) = &active.backend
            && !native.has_events()
            && (probe.alive)()
        {
            probe.draining = true;
            // A user Stop during the drain must still set active.stopping.
            native.stop();
        } else {
            active.probe = None;
        }
    }

    fn retry_plan(&self, done: &Recording, result: &Result<Session>) -> Option<Plan> {
        let probe = done.probe.as_ref()?;
        let plan = &done.plan;
        if !probe.draining()
            || done.stopping
            || done.automatic
            || self.repeat.is_some()
            || self.handoff.is_some()
            || !plan.monitor_only
            || plan.source != Source::Native
            || self.native_retry.as_ref()?.path != *plan.path.as_ref()?
            || !result.as_ref().is_err_and(|e| e.is::<NoNativeEvents>())
            || !(probe.alive)()
        {
            return None;
        }
        let remaining = plan.duration.checked_sub(done.began.elapsed())?;
        if remaining.is_zero() {
            return None;
        }
        let mut retry = plan.clone();
        retry.duration = remaining;
        retry.use_approved_console(plan.path.clone()?);
        Some(retry)
    }

    pub(in crate::desktop::live) fn retry_monitor(
        &mut self,
        done: &mut Recording,
        result: &Result<Session>,
    ) -> Result<bool> {
        let Some(plan) = self.retry_plan(done, result) else {
            if !done.stopping
                && done.probe.as_ref().is_some_and(NativeProbe::draining)
                && result.is_ok()
            {
                done.warnings.push(
                    "Native frames arrived in the final buffers. For a longer native monitor, turn off PresentMon fallback and start again.".into(),
                );
            }
            return Ok(false);
        };
        drop(done.recorder.take());
        self.begin(plan)
            .context("No native events. Could not start the approved PresentMon monitor.")?;
        Ok(true)
    }
}

#[cfg(windows)]
impl Desktop {
    pub(in crate::desktop::live) fn monitor_retry_control(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        use crate::desktop::ui::*;
        use gpui::prelude::*;
        let lang = self.prefs.language;
        let title = if self.live.native_retry.is_some() {
            "PresentMon fallback · On"
        } else {
            "PresentMon fallback"
        };
        let controls = col().child(row().child(fold(
            "native-fallback",
            lang.text(title),
            self.live.show_fallback,
            cx,
            |app| {
                app.live.show_fallback = !app.live.show_fallback;
            },
        )));
        if !self.live.show_fallback {
            return controls;
        }
        controls
            .child(label(lang.text("Try the selected console after four seconds without native frames. Only for manual or shortcut monitoring. Choose a program you trust."), 12., colors(cx).muted))
            .child(self.console_picker(cx))
            .child(toggle("approve-fallback", lang.text("Allow this console for this session"),
                self.live.native_retry.is_some(), self.prefs.presentmon.is_some(), cx,
                |app, enabled| {
                    app.live.native_retry = None;
                    if enabled && let Some(path) = &app.prefs.presentmon {
                        match ApprovedConsole::inspect(path) {
                            Ok((grant, _)) => app.live.native_retry = Some(grant),
                            Err(error) => app.fail(error.context("Could not approve PresentMon.")),
                        }
                    }
                }))
    }
}
