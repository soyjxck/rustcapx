//! Opt-in release checks. Only the native host activates this state machine.
mod feed;
mod install;
mod windows;

use super::{Desktop, theme::*};
use anyhow::{Result, anyhow};
use egui::{Context, Ui, ViewportCommand};
use feed::Release;
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const RELEASES: &str = "https://github.com/soyjxck/rustcapx/releases";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Mode {
    #[default]
    Off,
    Notify,
    OnExit,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Checked,
    Available(Release),
    Ready(String, Box<install::Prepared>),
    Failed(String),
    Installed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Check,
    Download,
    Install { restart: bool },
}

struct Task {
    action: Action,
    cancel: Arc<AtomicBool>,
    handle: JoinHandle<Result<State>>,
}

impl Task {
    fn join(self) -> State {
        match self.handle.join() {
            Ok(Ok(state)) => state,
            Ok(Err(err)) => State::Failed(format!("{err:#}")),
            Err(_) => State::Failed("The update task stopped unexpectedly.".into()),
        }
    }
}

#[derive(Default)]
pub(super) struct Updates {
    executable: Option<PathBuf>,
    next: Option<Instant>,
    state: State,
    task: Option<Task>,
}

impl Drop for Updates {
    fn drop(&mut self) {
        // A normal exit must never interrupt the swap or strand a PowerShell child.
        if let Some(task) = self.task.take() {
            task.cancel.store(true, Ordering::Relaxed);
            let _ = task.join();
        }
    }
}

impl Updates {
    pub(super) fn activate(&mut self) {
        self.executable = std::env::current_exe()
            .ok()
            .filter(|path| install::eligible(path).is_ok());
        self.next = Some(Instant::now() + Duration::from_secs(15));
    }

    fn start(&mut self, action: Action) {
        if self.task.is_some() {
            return;
        }
        let state = std::mem::take(&mut self.state);
        let current = self.executable.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let result = thread::Builder::new()
            .name("rustcapx-update".into())
            .spawn(move || match (action, state, current) {
                (Action::Check, _, _) => Ok(match windows::check(&flag)? {
                    Some(release) => State::Available(release),
                    None => State::Checked,
                }),
                (Action::Download, State::Available(release), Some(exe)) => {
                    let update = windows::prepare(&exe, &release, &flag)?;
                    Ok(State::Ready(release.version, Box::new(update)))
                }
                (Action::Install { .. }, State::Ready(_, prepared), Some(_)) => {
                    prepared.install()?;
                    Ok(State::Installed)
                }
                _ => Err(anyhow!("Check for a RustCapX update first.")),
            });
        match result {
            Ok(handle) => {
                self.task = Some(Task {
                    action,
                    cancel,
                    handle,
                })
            }
            Err(e) => self.state = State::Failed(format!("Could not start the update task. {e}")),
        }
        self.next = Some(Instant::now() + DAY);
    }

    fn poll(&mut self) -> Option<Action> {
        if !self.task.as_ref()?.handle.is_finished() {
            return None;
        }
        let task = self.task.take()?;
        let action = task.action;
        self.state = if task.cancel.load(Ordering::Relaxed) {
            let _ = task.join();
            State::Idle
        } else {
            task.join()
        };
        Some(action)
    }

    fn cancel(&mut self) {
        if let Some(task) = &self.task {
            if !matches!(task.action, Action::Install { .. }) {
                task.cancel.store(true, Ordering::Relaxed);
            }
        } else {
            self.state = State::Idle;
        }
        self.next = Some(Instant::now() + DAY);
    }

    fn automatic(&self, mode: Mode, now: Instant, closing: bool) -> Option<Action> {
        if self.task.is_some() || mode == Mode::Off {
            return None;
        }
        match self.state {
            State::Ready(..) if closing && mode == Mode::OnExit => {
                Some(Action::Install { restart: false })
            }
            _ if closing => None,
            State::Available(_) if mode == Mode::OnExit && self.executable.is_some() => {
                Some(Action::Download)
            }
            State::Idle | State::Checked | State::Failed(_)
                if self.next.is_some_and(|t| t <= now) =>
            {
                Some(Action::Check)
            }
            _ => None,
        }
    }
}

impl Desktop {
    pub(super) fn update_idle(&mut self) -> bool {
        !self.live.busy()
            && !self.jobs.busy()
            && !self.modal()
            && !self.allow_close
            && self.screenshot.is_none()
            && !self.game_media.busy()
            && !self.pacer.timer_active()
    }

    fn safe_to_install(&mut self) -> bool {
        self.update_idle() && !self.records.iter().any(|r| r.unsaved)
    }

    fn restart_updated(&self) -> Result<()> {
        let path = self
            .updates
            .executable
            .as_ref()
            .ok_or_else(|| anyhow!("Missing installation path."))?;
        let mut app = std::process::Command::new(path);
        if self.profile.is_portable() {
            app.arg("--portable");
        }
        if self.opaque {
            app.arg("--opaque");
        }
        // Never replay old capture, file, or game arguments.
        app.spawn()?;
        Ok(())
    }

    /// Return true only while the native host must suspend normal input.
    pub(super) fn drive_updates(&mut self, ctx: &Context) -> bool {
        let lang = self.prefs.language;
        let closing = ctx.input(|i| i.viewport().close_requested());
        let mode = self.prefs.updates;
        if let Some(action) = self.updates.poll() {
            match &self.updates.state {
                State::Available(r) => self.inform(format!(
                    "RustCapX {} is available. Open Settings → Updates.",
                    r.version
                )),
                State::Ready(v, _) => {
                    self.inform(format!("RustCapX {v} verified. Open Settings → Updates."))
                }
                State::Installed => {
                    if matches!(action, Action::Install { restart: true })
                        && self.restart_updated().is_err()
                    {
                        self.fail(anyhow!(
                            "Update installed. Close RustCapX and reopen it manually."
                        ));
                    } else {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                        return true;
                    }
                }
                State::Failed(_) if matches!(action, Action::Install { .. }) => {
                    if closing {
                        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                    }
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    self.select_page(super::Page::Settings);
                }
                _ => {}
            }
        }
        let now = Instant::now();
        if let Some(action) = self.updates.automatic(mode, now, closing) {
            if self.safe_to_install() {
                self.updates.start(action);
            } else if !closing {
                ctx.request_repaint_after(Duration::from_secs(5));
            }
        }
        if let Some(task) = &self.updates.task {
            ctx.request_repaint_after(Duration::from_millis(150));
            if matches!(task.action, Action::Install { .. }) {
                if closing {
                    ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                }
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(ui.available_height() * 0.4);
                        ui.spinner();
                        ui.heading(lang.text("Installing RustCapX"));
                        ui.label(lang.text("Keeping a backup of the previous version."));
                    });
                });
                return true;
            }
        } else if mode != Mode::Off
            && let Some(next) = self.updates.next
            && next > now
        {
            ctx.request_repaint_after(next - now);
        }
        false
    }

    pub(super) fn update_settings(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        let idle = self.update_idle();
        let clean = idle && !self.records.iter().any(|r| r.unsaved);
        let packaged = self.updates.executable.is_some();
        let mut mode = self.prefs.updates;
        let mut requested = None;
        let mut cancel = false;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section(ui, lang.text("Updates"));
                small(ui, concat!("RustCapX ", env!("CARGO_PKG_VERSION")));
                let check = idle && self.updates.task.is_none()
                    && !matches!(self.updates.state, State::Ready(..) | State::Installed);
                if ui.add_enabled(check, secondary(lang.text("Check for updates"))).clicked() {
                    requested = Some(Action::Check);
                }
                ui.hyperlink_to(lang.text("GitHub releases"), RELEASES);
            });
            ui.horizontal_wrapped(|ui| {
                for (value, title) in [
                    (Mode::Off, lang.text("Manual")),
                    (Mode::Notify, lang.text("Notify me")),
                    (Mode::OnExit, lang.text("Install on exit")),
                ] {
                    let enabled = value != Mode::OnExit || packaged;
                    let choice = ui.add_enabled_ui(enabled, |ui| option(ui, title, mode == value));
                    if choice.inner.clicked() {
                        mode = value;
                    }
                }
                small(ui, match mode {
                    Mode::Off => lang.text("Only check GitHub when you ask."),
                    Mode::Notify => lang.text("Check GitHub at startup and daily while idle."),
                    Mode::OnExit => lang.text("Check daily, download automatically and install on a normal exit."),
                });
            });
            if packaged {
                small(ui, lang.text("RustCapX verifies each update with the project's signing key before installing it."));
            } else {
                small(ui, lang.text("This copy can check for releases. Installation needs the full portable ZIP extracted to a local folder."));
            }
            if let Some(task) = &self.updates.task {
                ui.horizontal_wrapped(|ui| {
                    ui.spinner();
                    ui.label(match task.action {
                        Action::Check => lang.text("Checking GitHub…"),
                        Action::Download => lang.text("Downloading and checking signatures…"),
                        Action::Install { .. } => lang.text("Installing…"),
                    });
                    if !matches!(task.action, Action::Install { .. }) {
                        cancel = ui.small_button(lang.text("Cancel")).clicked();
                    }
                });
                return;
            }
            match &self.updates.state {
                State::Available(release) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(format!("RustCapX {} available", release.version));
                        let url = format!("{RELEASES}/tag/{}", release.tag);
                        ui.hyperlink_to(lang.text("Release notes"), url);
                        if packaged && ui.add_enabled(idle, action(ui, lang.text("Download and verify"))).clicked() {
                            requested = Some(Action::Download);
                        }
                    });
                }
                State::Ready(version, _) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(format!("RustCapX {version} verified"));
                        if ui.add_enabled(clean, action(ui, lang.text("Install and restart"))).clicked() {
                            requested = Some(Action::Install { restart: true });
                        }
                        cancel = ui.add(secondary(lang.text("Discard update"))).clicked();
                    });
                    small(ui, if clean {
                        lang.text("Save settings before restarting. A backup of the old package stays in the app folder.")
                    } else {
                        lang.text("Finish captures and save or close unsaved records first.")
                    });
                }
                State::Failed(reason) => { ui.colored_label(colors(ui).red, reason); }
                State::Checked => { small(ui, lang.text("No newer RustCapX update found.")); }
                State::Installed => { small(ui, lang.text("Update installed. Reopen RustCapX to use it.")); }
                State::Idle => {}
            }
        });
        if mode != self.prefs.updates {
            match self.profile.save_updates(mode) {
                Ok(()) => {
                    self.prefs.updates = mode;
                    if mode == Mode::Off {
                        self.updates.cancel();
                    } else {
                        self.updates.next = Some(Instant::now());
                    }
                    ui.ctx().request_repaint();
                }
                Err(err) => self.fail(err),
            }
        }
        if cancel {
            self.updates.cancel();
        } else if let Some(action) = requested {
            self.updates.start(action);
        }
        if self.updates.task.is_some() {
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn available() -> State {
        State::Available(Release {
            version: "1.2.3".to_string(),
            tag: "v1.2.3".to_string(),
            size: 10,
            sha256: "aa".repeat(32),
            authenticode: false,
        })
    }

    #[test]
    fn no_background_work_without_consent_and_an_active_host() {
        let now = Instant::now();
        let mut updates = Updates::default();
        assert!(updates.automatic(Mode::Notify, now, false).is_none());
        updates.next = Some(now);
        assert!(updates.automatic(Mode::Off, now, false).is_none());
        assert!(updates.automatic(Mode::Notify, now, true).is_none());
        assert!(matches!(
            updates.automatic(Mode::Notify, now, false),
            Some(Action::Check)
        ));
        updates.next = Some(now + DAY);
        assert!(updates.automatic(Mode::OnExit, now, false).is_none());
        updates.state = available();
        assert!(updates.automatic(Mode::OnExit, now, false).is_none());
        updates.executable = Some(PathBuf::from("example"));
        assert!(updates.automatic(Mode::Notify, now, false).is_none());
        assert!(updates.automatic(Mode::OnExit, now, true).is_none());
        assert!(matches!(
            updates.automatic(Mode::OnExit, now, false),
            Some(Action::Download)
        ));
        updates.cancel();
        assert!(updates.automatic(Mode::OnExit, now, false).is_none());
    }

    #[test]
    fn canceled_results_cannot_schedule_a_download() {
        let mut updates = Updates {
            executable: Some(PathBuf::from("example")),
            task: Some(Task {
                action: Action::Check,
                cancel: Arc::new(AtomicBool::new(false)),
                handle: thread::spawn(|| Ok(available())),
            }),
            state: State::Idle,
            next: None,
        };
        updates.cancel();
        let start = Instant::now();
        while updates.poll().is_none() {
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::yield_now();
        }
        assert!(matches!(updates.state, State::Idle));
        assert!(
            updates
                .automatic(Mode::OnExit, Instant::now(), false)
                .is_none()
        );
    }

    #[test]
    fn restart_only_from_an_idle_workspace_without_unsaved_work() {
        let mut desktop = Desktop::default();
        assert!(desktop.safe_to_install());
        desktop.records[0].unsaved = true;
        assert!(!desktop.safe_to_install());
        desktop.records[0].unsaved = false;
        desktop.confirm_close = true;
        assert!(!desktop.safe_to_install());
        desktop.confirm_close = false;
        desktop.replay_open_run(None).unwrap();
        assert!(!desktop.safe_to_install());
    }
}
