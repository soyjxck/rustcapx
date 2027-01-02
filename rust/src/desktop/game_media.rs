//! The window list, destination and capture limit are local to this desktop session.
use super::{Desktop, Page, ui::*};
use crate::{
    game_media::{Action, Choice, FPS, Job, MAX_MIB, MAX_SECONDS, Phase, Status, Target},
    platform,
};
use anyhow::{Result, anyhow};
use gpui::{Context, Div, prelude::*};
use std::path::PathBuf;

type Text<'a> = &'a dyn Fn(&'static str) -> &'static str;

pub struct State {
    // Join the capture worker before releasing the UI's WinRT apartment.
    job: Option<Job>,
    target: Option<Target>,
    choices: Option<Vec<Choice>>,
    list_id: usize,
    expanded: bool,
    folder: Option<PathBuf>,
    seconds: u32,
    feedback: Option<(bool, String)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            job: None,
            target: None,
            choices: None,
            list_id: 0,
            expanded: false,
            folder: None,
            seconds: 30,
            feedback: None,
        }
    }
}

impl State {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// The host's close prompt keeps polling until the pending file is settled.
    pub fn stop_for_exit(&self) {
        if let Some(job) = &self.job {
            job.stop();
        }
    }

    /// A host failure must stop acquisition before other shutdown work begins.
    pub fn abort(&self) {
        if let Some(job) = &self.job {
            job.discard();
        }
    }

    /// What changes on the screen without a click.
    pub fn shown(&self) -> (Option<Status>, bool, bool, Option<(bool, String)>) {
        (
            self.job.as_ref().map(Job::status),
            self.target.is_some(),
            self.choices.is_some(),
            self.feedback.clone(),
        )
    }

    /// Call on every desktop update, even when the Capture page is hidden.
    fn poll(&mut self, picker_visible: bool, t: Text<'_>) -> Option<Result<String>> {
        if !picker_visible {
            self.choices = None;
        }
        if let Some(job) = &mut self.job {
            let result = job.poll()?;
            self.job = None;
            let message = match result {
                Ok(Some(saved)) => {
                    // A generated basename is safe for the app-wide completion toast.
                    let name = saved.path.file_name().unwrap_or_default().to_string_lossy();
                    let [w, h] = saved.dimensions;
                    Ok(format!(
                        "{}  {name}  ·  {w} × {h}  ·  {} {}",
                        t("Saved"),
                        saved.frames,
                        frame_word(saved.frames, t)
                    ))
                }
                Ok(None) => {
                    self.target = None;
                    Ok(t("Capture discarded.").to_owned())
                }
                Err(error) => {
                    self.target = None;
                    Err(anyhow!(error.to_string()))
                }
            };
            self.feedback = Some(match &message {
                Ok(text) => (false, text.clone()),
                Err(error) => (true, error.to_string()),
            });
            return Some(message);
        }
        if self.target.as_ref().is_some_and(Target::closed) {
            self.target = None;
            self.feedback = Some((true, t("The selected window closed.").to_owned()));
        }
        None
    }

    fn folder_picked(&mut self, result: Result<Option<PathBuf>>) {
        if self.busy() {
            return;
        }
        match result {
            Ok(Some(path)) => {
                self.folder = Some(path);
                self.feedback = None;
            }
            Ok(None) => (),
            Err(err) => self.feedback = Some((true, err.to_string())),
        }
    }

    fn refresh_windows(&mut self) {
        if self.busy() {
            return;
        }
        self.target = None;
        self.feedback = None;
        self.list_id = self.list_id.wrapping_add(1);
        self.choices = match Choice::available() {
            Ok(choices) => Some(choices),
            Err(err) => {
                self.feedback = Some((true, err.to_string()));
                None
            }
        };
    }

    fn select_window(&mut self, list_id: usize, index: usize) {
        // A click from an older list must never bind a different window at the same index.
        if list_id != self.list_id || self.busy() {
            return;
        }
        let Some(choices) = &mut self.choices else {
            return;
        };
        if index >= choices.len() {
            return;
        }
        let choice = choices.swap_remove(index);
        self.choices = None;
        match choice.select() {
            Ok(target) => self.target = Some(target),
            Err(error) => self.feedback = Some((true, error.to_string())),
        }
    }

    fn ready(&self) -> bool {
        self.job.is_none()
            && self.choices.is_none()
            && self.folder.is_some()
            && self.target.as_ref().is_some_and(|target| !target.closed())
    }

    fn start(&mut self, action: Action) {
        if !self.ready() {
            return;
        }
        if let (Some(target), Some(folder)) = (&self.target, &self.folder) {
            self.feedback = None;
            match Job::start(target, folder, action) {
                Ok(job) => self.job = Some(job),
                Err(error) => {
                    self.target = None;
                    self.feedback = Some((true, error.to_string()));
                }
            }
        }
    }
}

impl Desktop {
    pub(super) fn media_controls_visible(&self) -> bool {
        self.page == Page::Capture
            && self.game_media.expanded
            && !self.large_view
            && !self.modal()
            && !self.allow_close
            && !self.updates.installing()
    }

    fn start_media(&mut self, action: Action) {
        if self.media_controls_visible() {
            self.game_media.start(action);
        }
    }

    /// Poll even when the Capture page is hidden. Report whether the host must
    /// confirm a close before consuming a completion (including a pending error).
    pub(super) fn poll_media(&mut self, closing: bool) -> bool {
        let pending = closing && self.game_media.busy();
        if pending {
            self.game_media.stop_for_exit();
        }
        let lang = self.prefs.language;
        // A file dialog covers the controls for a moment. That does not close their window list.
        let visible = !closing && (self.picking() || self.media_controls_visible());
        if let Some(result) = self.game_media.poll(visible, &|s| lang.text(s)) {
            self.close_wait = None;
            self.abandon_writes = false;
            match result {
                Ok(message) => self.inform(message),
                Err(error) => self.fail(error),
            }
        }
        pending
    }

    /// Keep the stop control available in every workspace, including large view.
    /// Only the Capture page shows the window title or destination.
    pub(super) fn media_status(&self, cx: &mut Context<Self>) -> Option<Div> {
        let status = self.game_media.job.as_ref()?.status();
        let lang = self.prefs.language;
        let p = colors(cx);
        let color = match status.phase {
            Phase::Recording | Phase::Waiting => p.red,
            _ => p.text,
        };
        let mut bar = row()
            .w_full()
            .flex_none()
            .flex_wrap()
            .bg(p.panel)
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(p.border)
            .child(
                label(status_text(status, &|s| lang.text(s)), 14., color)
                    .font_weight(gpui::FontWeight::SEMIBOLD),
            );
        match status.phase {
            Phase::Recording => {
                bar = bar
                    .child(button(
                        "media-stop",
                        lang.text("Stop and save"),
                        true,
                        true,
                        cx,
                        |app| app.game_media.stop_for_exit(),
                    ))
                    .child(button(
                        "media-discard",
                        lang.text("Discard clip"),
                        false,
                        true,
                        cx,
                        |app| app.game_media.abort(),
                    ));
            }
            Phase::Preparing | Phase::Waiting | Phase::Finishing => {
                bar = bar.child(button(
                    "media-cancel",
                    lang.text("Cancel"),
                    false,
                    true,
                    cx,
                    |app| app.game_media.abort(),
                ));
            }
            Phase::Discarding | Phase::Publishing => {}
        }
        Some(bar)
    }

    pub(super) fn media_controls(&mut self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let state = &self.game_media;
        let title = lang.text("Game screenshots and video");
        let mut panel =
            card(p).child(
                row().child(fold("media-expand", title, state.expanded, cx, |app| {
                    let state = &mut app.game_media;
                    state.expanded = !state.expanded;
                    if !state.expanded {
                        state.choices = None;
                    }
                })),
            );
        if !state.expanded {
            return panel;
        }
        let idle = !state.busy();
        let ready = state.ready();
        let path = state
            .folder
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| lang.text("No folder selected").to_owned());
        panel = panel
            .child(label(
                lang.text(
                    "Choose one visible game window and a save folder. No audio is recorded.",
                ),
                13.,
                p.text,
            ))
            .child(self.media_window_picker(cx))
            .child(
                row()
                    .child(button_with_context(
                        "media-folder",
                        lang.text("Choose folder…"),
                        false,
                        idle && !self.live.busy(),
                        cx,
                        |app, cx| {
                            app.pick_with(platform::Pick::Folder, cx, |app, answer| {
                                app.game_media.folder_picked(answer);
                            });
                        },
                    ))
                    .child(media_detail("media-path", path, p)),
            );
        if self.live.busy() {
            panel = panel.child(label(
                lang.text("Finish the timing session before opening a folder dialog."),
                12.,
                p.muted,
            ));
        }
        let mut limits = row()
            .flex_wrap()
            .child(label(lang.text("Clip limit"), 13., p.text));
        for seconds in [10, 30, MAX_SECONDS] {
            limits = limits.child(choice(
                ("media-duration", seconds as usize),
                format!("{seconds} s"),
                state.seconds == seconds,
                idle,
                cx,
                move |app| {
                    if !app.game_media.busy() {
                        app.game_media.seconds = seconds;
                    }
                },
            ));
        }
        panel = panel
            .child(limits.child(label(
                format!("MP4 · H.264 · ≤ 1920 × 1080 · ≤ {FPS} fps · {MAX_MIB} MiB"),
                12.,
                p.muted,
            )))
            .child(label(
                lang.text("PNG keeps the window size. Maximum 10 MP and 8192 pixels per side."),
                12.,
                p.muted,
            ))
            .child(label(
                lang.text("Closing, minimizing or resizing the game discards an active clip."),
                12.,
                p.muted,
            ))
            .child(
                row()
                    .flex_wrap()
                    .child(button(
                        "media-screenshot",
                        lang.text("Save screenshot (PNG)"),
                        false,
                        ready,
                        cx,
                        |app| app.start_media(Action::Screenshot),
                    ))
                    .child(button(
                        "media-record",
                        lang.text("Record video (MP4)"),
                        false,
                        ready,
                        cx,
                        |app| {
                            app.start_media(Action::Video {
                                seconds: app.game_media.seconds,
                            })
                        },
                    )),
            );
        if let Some((bad, text)) = &state.feedback {
            panel = panel.child(label(text, 13., if *bad { p.red } else { p.text }));
        }
        panel
    }

    fn media_window_picker(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.game_media;
        let idle = !state.busy();
        let lang = self.prefs.language;
        let p = colors(cx);
        let title = if state.choices.is_some() {
            "Refresh"
        } else {
            "Choose window…"
        };
        let mut controls = row().child(button(
            "media-choose",
            lang.text(title),
            false,
            idle,
            cx,
            |app| app.game_media.refresh_windows(),
        ));
        let Some(choices) = &state.choices else {
            if let Some(target) = &state.target {
                controls = controls
                    .child(button(
                        "media-clear",
                        lang.text("Clear"),
                        false,
                        idle,
                        cx,
                        |app| app.game_media.target = None,
                    ))
                    .child(media_detail("media-target", target.label(), p));
            } else {
                controls = controls.child(label(lang.text("No window selected"), 13., p.muted));
            }
            return controls;
        };
        controls = controls.child(button(
            "media-close-list",
            lang.text("Cancel"),
            false,
            idle,
            cx,
            |app| app.game_media.choices = None,
        ));
        let picker = col().child(controls);
        if choices.is_empty() {
            return picker.child(label(
                lang.text("Restore a game window and refresh the list."),
                13.,
                p.muted,
            ));
        }
        let list_id = state.list_id;
        let mut list = super::list::column(("media-window-list", list_id), 180.);
        for (index, choice) in choices.iter().enumerate() {
            let text = choice.label();
            list = list.child(
                button(
                    ("media-window", index),
                    text.clone(),
                    false,
                    idle,
                    cx,
                    move |app| app.game_media.select_window(list_id, index),
                )
                .justify_start()
                .w_full()
                .truncate()
                .tooltip(move |_, cx| cx.new(|_| MediaTooltip(text.clone())).into()),
            );
        }
        picker.child(list)
    }
}

fn media_detail(id: &'static str, text: String, p: Palette) -> impl IntoElement {
    label(&text, 13., p.muted)
        .id(id)
        .flex_1()
        .min_w(px(0.))
        .truncate()
        .tooltip(move |_, cx| cx.new(|_| MediaTooltip(text.clone())).into())
}

struct MediaTooltip(String);

impl Render for MediaTooltip {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = colors(cx);
        label(&self.0, 13., p.text)
            .whitespace_normal()
            .p_2()
            .max_w(px(540.))
            .bg(p.tile)
            .rounded_md()
            .border_1()
            .border_color(p.border)
    }
}

fn frame_word(count: u32, t: Text<'_>) -> &'static str {
    if count == 1 { t("frame") } else { t("frames") }
}

fn status_text(status: Status, t: Text<'_>) -> String {
    match status.phase {
        Phase::Preparing => t("Preparing window capture…").to_owned(),
        Phase::Waiting => t("Waiting for the first frame…").to_owned(),
        Phase::Recording => {
            let limit = match status.action {
                Action::Video { seconds } => seconds,
                _ => 0,
            };
            format!(
                "{}  {:.1} / {limit} s  ·  {} {}",
                t("Recording video"),
                status.elapsed.as_secs_f32(),
                status.frames,
                frame_word(status.frames, t)
            )
        }
        Phase::Finishing | Phase::Publishing => t("Saving media…").to_owned(),
        Phase::Discarding => t("Discarding media…").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_media::PATIENCE;
    use std::{
        fs, thread,
        time::{Duration, Instant},
    };

    #[test]
    fn close_finishes_video_and_cancels_pending_stills_before_updates_resume() -> Result<()> {
        for action in [Action::Video { seconds: 30 }, Action::Screenshot] {
            let folder = tempfile::tempdir()?;
            let mut app = Desktop::default();
            assert!(app.update_idle());
            app.game_media.job = Some(Job::synthetic(folder.path(), action)?);
            assert!(!app.update_idle());
            assert!(
                app.picker::<()>(|| panic!("Unexpected file dialog"))
                    .is_err()
            );

            assert!(!app.tick(true));
            let deadline = Instant::now() + PATIENCE;
            while app.media_busy() {
                assert!(app.confirm_close && !app.allow_close);
                assert!(Instant::now() < deadline, "Pending media was not settled.");
                thread::sleep(Duration::from_millis(10));
                assert!(!app.tick(false));
            }
            assert!(app.confirm_close && !app.allow_close);
            let feedback = &app.game_media.feedback;
            assert!(
                matches!(feedback, Some((false, _))),
                "{action:?}: {feedback:?}"
            );
            app.confirm_close = false;
            assert!(app.update_idle());
            let files = fs::read_dir(folder.path())?.collect::<std::io::Result<Vec<_>>>()?;
            match action {
                Action::Screenshot => assert!(files.is_empty()),
                Action::Video { .. } => {
                    assert_eq!(
                        files.len(),
                        1,
                        "video completion: {:?}",
                        app.game_media.feedback
                    );
                    assert_eq!(files[0].path().extension().unwrap(), "mp4");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn close_does_not_hide_a_video_error_delivered_in_the_same_frame() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let mut app = Desktop::default();
        app.game_media.job = Some(Job::failed_video(folder.path())?);
        assert!(!app.tick(true));
        assert!(!app.media_busy());
        assert!(app.notice.as_ref().is_some_and(|notice| notice.error));
        assert!(app.confirm_close && !app.allow_close);
        assert!(!app.update_idle());
        assert_eq!(fs::read_dir(folder.path())?.count(), 0);
        Ok(())
    }

    #[gpui::test]
    fn default_and_cancelled_picker_are_inert(cx: &mut gpui::TestAppContext) {
        let desktop = cx.new(|_| Desktop::default());
        desktop.update(cx, |app, cx| {
            begin_frame(Palette::new(app.prefs.appearance), cx);
            app.select_page(Page::Capture);
            assert!(!app.poll_media(false));
            assert!(app.media_status(cx).is_none());
            let _ = app.media_controls(cx);
            app.game_media.expanded = true;
            let _ = app.media_controls(cx);
            let state = &mut app.game_media;
            state.folder_picked(Ok(None));
            state.start(Action::Screenshot);
            state.start(Action::Video { seconds: 30 });
            assert!(state.folder.is_none() && state.target.is_none() && state.choices.is_none());
            assert!(!state.busy() && !state.ready());
            state.choices = Some(Vec::new());
            assert!(!app.poll_media(false));
            assert!(app.game_media.choices.is_some());
            app.select_page(Page::Library);
            assert!(!app.poll_media(false));
            assert!(app.game_media.choices.is_none());
        });
    }

    #[gpui::test]
    fn a_folder_dialog_keeps_the_window_list_and_starts_nothing(cx: &mut gpui::TestAppContext) {
        let user = crate::desktop::picker::tests::User::default();
        let desktop = cx.new(|_| Desktop::default());
        desktop.update(cx, |app, cx| {
            app.file_dialog = user.picker();
            app.select_page(Page::Capture);
            app.game_media.expanded = true;
            app.game_media.choices = Some(Vec::new());
            app.pick_with(platform::Pick::Folder, cx, |app, answer| {
                app.game_media.folder_picked(answer);
            });
            assert!(app.picking() && !app.media_controls_visible());
            assert!(!app.poll_media(false));
            assert!(app.game_media.choices.is_some());
        });
        assert_eq!(user.asked(), [platform::Pick::Folder]);
        user.answers(Ok(Some("clips".into())));
        cx.run_until_parked();
        cx.advance_clock(Duration::from_millis(20));
        desktop.update(cx, |app, _| {
            assert!(!app.picking() && !app.poll_media(false));
            assert!(app.game_media.choices.is_some());
            assert_eq!(app.game_media.folder, Some("clips".into()));
        });
    }

    #[test]
    fn status_has_a_countdown_and_no_private_identifiers() {
        let status = Status {
            action: Action::Video { seconds: 10 },
            phase: Phase::Recording,
            elapsed: Duration::from_millis(2400),
            frames: 72,
        };
        let label = status_text(status, &|s| s);
        assert!(label.contains("2.4 / 10 s") && label.contains("72 frames"));
    }
}
