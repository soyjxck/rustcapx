//! Opt-in release checks. Only the native host activates this state machine.
mod feed;
mod install;
mod windows;

use super::{Desktop, Page, language::Language, ui::*};
use anyhow::{Result, anyhow};
use feed::Release;
use gpui::{Animation, AnimationExt, Context, Div, div, prelude::*, px};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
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
    Failed(Cow<'static, str>),
    Installed,
}

impl State {
    /// A text with a path or a message of Windows is not translated.
    fn failure(&self, lang: Language) -> Option<String> {
        match self {
            Self::Failed(Cow::Borrowed(text)) => Some(lang.text(text).into()),
            Self::Failed(Cow::Owned(text)) => Some(text.clone()),
            _ => None,
        }
    }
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
            Ok(Err(err)) => State::Failed(match err.downcast_ref::<&'static str>() {
                // A fixed text can be translated.
                Some(text) if err.source().is_none() => Cow::Borrowed(text),
                _ => format!("{err:#}").into(),
            }),
            Err(_) => State::Failed("The update task stopped unexpectedly.".into()),
        }
    }
}

#[derive(Default)]
pub(super) struct Updates {
    /// Only set if this copy can be replaced.
    executable: Option<PathBuf>,
    /// The package is complete, but runs as administrator.
    elevated: bool,
    backups: Vec<install::Backup>,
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
        self.locate(std::env::current_exe().ok(), windows::elevated());
        self.next = Some(Instant::now() + Duration::from_secs(15));
    }

    /// Settle before any download whether this copy can be replaced.
    fn locate(&mut self, current: Option<PathBuf>, elevated: bool) {
        // Windows repeats the form a launcher used. The scripts take no \\?\ paths.
        let plain = |path: PathBuf| match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
            Some(plain) => PathBuf::from(plain),
            None => path,
        };
        let current = current
            .map(plain)
            .filter(|path| install::eligible(path).is_ok());
        self.elevated = elevated && current.is_some();
        self.executable = current.filter(|_| !elevated);
        // An interrupted swap leaves no complete package. Keep its folders for recovery.
        if let Some(root) = self.executable.as_deref().and_then(Path::parent) {
            install::remove_abandoned(root);
            self.backups = install::older_backups(root);
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.task.is_some()
    }

    pub(super) fn installing(&self) -> bool {
        self.task
            .as_ref()
            .is_some_and(|task| matches!(task.action, Action::Install { .. }))
    }

    fn can_start(&self, action: Action) -> bool {
        self.task.is_none()
            && match action {
                Action::Check => !matches!(self.state, State::Ready(..) | State::Installed),
                Action::Download => {
                    self.executable.is_some() && matches!(self.state, State::Available(_))
                }
                Action::Install { .. } => {
                    self.executable.is_some() && matches!(self.state, State::Ready(..))
                }
            }
    }

    fn start(&mut self, action: Action) {
        if !self.can_start(action) {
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
            Err(e) => {
                self.state = State::Failed(format!("Could not start the update task. {e}").into())
            }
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
            State::Ready(..) if closing && mode == Mode::OnExit && self.executable.is_some() => {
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
        !self.updates.installing()
            && !self.live.busy()
            && !self.jobs.busy()
            && !self.modal()
            && !self.allow_close
            && self.screenshot.is_none()
            && !self.game_media.busy()
            && !self.pacer.timer_active()
    }

    fn safe_to_install(&mut self) -> bool {
        self.update_idle() && !self.records.iter().any(|r| r.unsaved) && !self.profile.behind()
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

    /// The host ticks even while minimized. Suspend normal input and block
    /// close requests throughout the swap, including the tick that starts it.
    pub(super) fn drive_updates(&mut self, closing: bool) -> bool {
        let lang = self.prefs.language;
        if let Some(action) = self.updates.poll() {
            match &self.updates.state {
                State::Available(r) => self.inform(lang.message(
                    "RustCapX {} is available. Open Settings → Updates.",
                    [r.version.clone()],
                )),
                State::Ready(v, _) => self.inform(lang.message(
                    "RustCapX {} verified. Open Settings → Updates.",
                    [v.clone()],
                )),
                State::Installed => {
                    if matches!(action, Action::Install { restart: true })
                        && self.restart_updated().is_err()
                    {
                        self.fail(anyhow!(
                            lang.text("Update installed. Close RustCapX and reopen it manually.")
                        ));
                        return closing;
                    }
                    self.allow_close = true;
                    return true;
                }
                State::Failed(_) if matches!(action, Action::Install { .. }) => {
                    self.show_install_failure();
                    return closing;
                }
                _ => {}
            }
        }
        if let Some(action) = self
            .updates
            .automatic(self.prefs.updates, Instant::now(), closing)
            && self.safe_to_install()
        {
            return self.start_update(action);
        }
        self.updates.installing()
    }

    /// Nothing keeps the app open any more. Return true if an update was waiting
    /// for that. It closes the app when it is done.
    pub(super) fn install_on_exit(&mut self) -> bool {
        let Some(action) = self
            .updates
            .automatic(self.prefs.updates, Instant::now(), true)
        else {
            return false;
        };
        self.confirm_close = false;
        self.start_update(action)
    }

    /// Return true for an installation. It holds a close request even if it fails.
    fn start_update(&mut self, action: Action) -> bool {
        self.updates.start(action);
        let install = matches!(action, Action::Install { .. });
        // Thread creation itself can fail before there is a task to poll.
        if install && !self.updates.installing() {
            self.show_install_failure();
        }
        install
    }

    fn show_install_failure(&mut self) {
        self.large_view = false;
        self.select_page(Page::Settings);
        if let Some(reason) = self.updates.state.failure(self.prefs.language) {
            self.fail(anyhow!(reason));
        }
    }

    pub(super) fn update_modal(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.updates.installing() {
            return None;
        }
        let p = colors(cx);
        let lang = self.prefs.language;
        Some(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.bg)
                .child(
                    card(p)
                        .max_w(px(420.))
                        .items_center()
                        .child(
                            row()
                                .child(progress_light(p))
                                .child(heading(lang.text("Installing RustCapX"), p)),
                        )
                        .child(label(
                            lang.text("Keeping a backup of the previous version."),
                            13.,
                            p.muted,
                        )),
                ),
        )
    }

    fn set_update_mode(&mut self, mode: Mode) {
        if mode == self.prefs.updates
            || self.updates.installing()
            || (mode == Mode::OnExit && self.updates.executable.is_none())
        {
            return;
        }
        match self.profile.save_updates(mode) {
            Ok(()) => {
                self.prefs.updates = mode;
                if mode == Mode::Off {
                    self.updates.cancel();
                } else {
                    self.updates.next = Some(Instant::now());
                }
            }
            Err(error) => self.fail(error),
        }
    }

    fn request_update(&mut self, action: Action) {
        // Button callbacks can run after a new capture or edit has started.
        let ready = match action {
            Action::Install { .. } => {
                // A restart bypasses the ordinary close request. Save even the most recent
                // edit before the installer can replace the program and relaunch it.
                self.keep_settings(true);
                self.safe_to_install()
            }
            _ => self.update_idle(),
        };
        if ready {
            self.updates.start(action);
        }
    }

    fn delete_older_backups(&mut self) {
        let Some(root) = self.updates.executable.as_deref().and_then(Path::parent) else {
            return;
        };
        // Look again. The list dates from the start.
        let result = install::delete_backups(root, &install::older_backups(root));
        self.updates.backups = install::older_backups(root);
        if let Err(error) = result {
            self.fail(error);
        }
    }

    fn backup_settings(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let idle = self.update_idle();
        let older = &self.updates.backups;
        if older.is_empty() {
            return None;
        }
        let lang = self.prefs.language;
        let count = older.len().to_string();
        let bytes: u64 = older.iter().map(|backup| backup.bytes).sum();
        let size = bytes.div_ceil(1_000_000).to_string();
        let text = lang.message(
            "Older backups: {} ({} MB). The newest backup stays.",
            [count, size],
        );
        Some(
            row()
                .flex_wrap()
                .child(label(text, 12., colors(cx).muted))
                .child(button(
                    "updates-backups",
                    lang.text("Delete older backups"),
                    false,
                    idle,
                    cx,
                    Self::delete_older_backups,
                )),
        )
    }

    pub(super) fn update_settings(&mut self, cx: &mut Context<Self>) -> Div {
        let backups = self.backup_settings(cx);
        self.update_status(cx).children(backups)
    }

    fn update_status(&mut self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let idle = self.update_idle();
        let packaged = self.updates.executable.is_some();
        let mode = self.prefs.updates;
        let header = row()
            .flex_wrap()
            .child(heading(lang.text("Updates"), p))
            .child(label(
                concat!("RustCapX ", env!("CARGO_PKG_VERSION")),
                12.,
                p.muted,
            ))
            .child(button(
                "updates-check",
                lang.text("Check for updates"),
                false,
                idle && self.updates.can_start(Action::Check),
                cx,
                |app| app.request_update(Action::Check),
            ))
            .child(button_with_context(
                "updates-releases",
                lang.text("GitHub releases"),
                false,
                true,
                cx,
                |_, cx| cx.open_url(RELEASES),
            ));
        let mut choices = row().flex_wrap();
        for (value, title) in [
            (Mode::Off, "Manual"),
            (Mode::Notify, "Notify me"),
            (Mode::OnExit, "Install on exit"),
        ] {
            choices = choices.child(button(
                ("updates-mode", value as usize),
                lang.text(title),
                mode == value,
                value != Mode::OnExit || packaged,
                cx,
                move |app| app.set_update_mode(value),
            ));
        }
        let summary = match mode {
            Mode::Off => "Only check GitHub when you ask.",
            Mode::OnExit if packaged => {
                "Check daily, download automatically and install on a normal exit."
            }
            Mode::Notify | Mode::OnExit => "Check GitHub at startup and daily while idle.",
        };
        let detail = if packaged {
            "RustCapX verifies each update with the project's signing key before installing it."
        } else if self.updates.elevated {
            "RustCapX runs as administrator and can only check for updates. Start it without administrator rights to install them."
        } else {
            "This copy can check for releases. Installation needs the full portable ZIP extracted to a local folder."
        };
        let panel = card(p)
            .child(header)
            .child(choices)
            .child(label(lang.text(summary), 13., p.text))
            .child(label(lang.text(detail), 12., p.muted));
        if let Some(task) = &self.updates.task {
            let description = match task.action {
                Action::Check => "Checking GitHub…",
                Action::Download => "Downloading and checking signatures…",
                Action::Install { .. } => "Installing…",
            };
            let mut progress = row().flex_wrap().child(progress_light(p)).child(label(
                lang.text(description),
                13.,
                p.text,
            ));
            if !self.updates.installing() {
                progress = progress.child(button(
                    "updates-cancel",
                    lang.text("Cancel"),
                    false,
                    !task.cancel.load(Ordering::Relaxed),
                    cx,
                    |app| app.updates.cancel(),
                ));
            }
            return panel.child(progress);
        }
        match &self.updates.state {
            State::Available(release) => {
                let url = format!("{RELEASES}/tag/{}", release.tag);
                let mut actions = row()
                    .flex_wrap()
                    .child(label(
                        lang.message("RustCapX {} available", [release.version.clone()]),
                        14.,
                        p.accent,
                    ))
                    .child(button_with_context(
                        "updates-notes",
                        lang.text("Release notes"),
                        false,
                        true,
                        cx,
                        move |_, cx| cx.open_url(&url),
                    ));
                if packaged {
                    actions = actions.child(button(
                        "updates-download",
                        lang.text("Download and verify"),
                        true,
                        idle,
                        cx,
                        |app| app.request_update(Action::Download),
                    ));
                }
                panel.child(actions)
            }
            State::Ready(version, _) => {
                let clean = idle && !self.records.iter().any(|r| r.unsaved);
                let detail = if clean {
                    "Save settings before restarting. A backup of the old package stays in the app folder."
                } else {
                    "Finish captures and save or close unsaved records first."
                };
                panel
                    .child(
                        row()
                            .flex_wrap()
                            .child(label(
                                lang.message("RustCapX {} verified", [version.clone()]),
                                14.,
                                p.green,
                            ))
                            .child(button(
                                "updates-install",
                                lang.text("Install and restart"),
                                true,
                                clean,
                                cx,
                                |app| app.request_update(Action::Install { restart: true }),
                            ))
                            .child(button(
                                "updates-discard",
                                lang.text("Discard update"),
                                false,
                                true,
                                cx,
                                |app| app.updates.cancel(),
                            )),
                    )
                    .child(label(lang.text(detail), 12., p.muted))
            }
            failed @ State::Failed(_) => {
                panel.children(failed.failure(lang).map(|text| label(text, 13., p.red)))
            }
            State::Checked => panel.child(label(
                lang.text("No newer RustCapX update found."),
                13.,
                p.muted,
            )),
            State::Installed => panel.child(label(
                lang.text("Update installed. Reopen RustCapX to use it."),
                13.,
                p.green,
            )),
            State::Idle => panel,
        }
    }
}

fn progress_light(p: Palette) -> impl IntoElement {
    div()
        .size(px(9.))
        .flex_none()
        .rounded_full()
        .bg(p.accent)
        .with_animation(
            "updates-progress",
            Animation::new(Duration::from_millis(1200)).repeat(),
            |dot, delta| dot.opacity(0.35 + 0.65 * (delta * std::f32::consts::PI).sin()),
        )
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
            elevated: false,
            backups: Vec::new(),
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
    fn desktop_shutdown_cancels_and_joins_the_update_worker() {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (done, completion) = std::sync::mpsc::channel();
        let handle = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !flag.load(Ordering::Relaxed) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(1));
            }
            done.send(flag.load(Ordering::Relaxed)).unwrap();
            Ok(State::Idle)
        });
        let updates = Updates {
            executable: None,
            elevated: false,
            backups: Vec::new(),
            next: None,
            state: State::Idle,
            task: Some(Task {
                action: Action::Download,
                cancel,
                handle,
            }),
        };
        drop(updates);
        assert_eq!(completion.try_recv(), Ok(true));
    }

    #[test]
    fn a_failure_is_translated_unless_it_carries_details() {
        let limited = || anyhow!("GitHub has limited requests. Try again later.");
        let denied = || anyhow!("Access denied").context("Could not delete C:\\Backup");
        for (error, text) in [
            (
                limited(),
                "GitHub hat die Anfragen begrenzt. Versuche es später erneut.",
            ),
            (denied(), "Could not delete C:\\Backup: Access denied"),
        ] {
            let task = Task {
                action: Action::Check,
                cancel: Arc::default(),
                handle: thread::spawn(|| Err(error)),
            };
            assert_eq!(task.join().failure(Language::German).as_deref(), Some(text));
        }
    }

    #[test]
    fn translated_messages_keep_a_slot_for_every_value() {
        for (message, slots) in [
            ("RustCapX {} available", 1),
            ("RustCapX {} verified", 1),
            ("RustCapX {} is available. Open Settings → Updates.", 1),
            ("RustCapX {} verified. Open Settings → Updates.", 1),
            ("Older backups: {} ({} MB). The newest backup stays.", 2),
        ] {
            for lang in Language::ALL {
                let text = lang.text(message);
                assert_eq!(text.matches("{}").count(), slots, "{text}");
                assert_eq!(text == message, lang == Language::English, "{text}");
            }
        }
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
