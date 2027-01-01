//! Desktop-only controls. The host supplies its own translated labels, panel
//! frame, modal folder picker and completion toast. No preferences are written.
use crate::game_media::{Action, Choice, FPS, Job, MAX_MIB, MAX_SECONDS, Phase, Status, Target};
use anyhow::{Result, anyhow};
use egui::{Button, Context, Label, RichText, ScrollArea, TopBottomPanel, Ui};
use std::{path::PathBuf, time::Duration};

type Text<'a> = &'a dyn Fn(&'static str) -> &'static str;

pub struct State {
    // Join the capture worker before releasing the UI's WinRT apartment.
    job: Option<Job>,
    target: Option<Target>,
    choices: Option<Vec<Choice>>,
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

    /// Call on every desktop update, even when the Capture page is hidden.
    pub fn poll(
        &mut self,
        ctx: &Context,
        picker_visible: bool,
        t: Text<'_>,
    ) -> Option<Result<String>> {
        if !picker_visible {
            self.choices = None;
        }
        if let Some(job) = &mut self.job {
            ctx.request_repaint_after(Duration::from_millis(80));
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

    /// A compact stop control stays above every workspace and the large view.
    /// No window title or directory is repeated outside this page.
    pub fn status_bar(&self, ctx: &Context, t: Text<'_>) {
        let Some(job) = &self.job else { return };
        let status = job.status();
        TopBottomPanel::top("game_media_status")
            .resizable(false)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let color = match status.phase {
                        Phase::Recording | Phase::Waiting => ui.visuals().error_fg_color,
                        _ => ui.visuals().strong_text_color(),
                    };
                    ui.label(RichText::new(status_text(status, t)).strong().color(color));
                    if status.phase == Phase::Recording {
                        if ui.button(t("Stop and save")).clicked() {
                            job.stop();
                        }
                        if ui.button(t("Discard clip")).clicked() {
                            job.discard();
                        }
                    } else if matches!(
                        status.phase,
                        Phase::Preparing | Phase::Waiting | Phase::Finishing
                    ) && ui.button(t("Cancel")).clicked()
                    {
                        job.discard();
                    }
                });
            });
    }

    /// True requests one host-owned folder dialog, after this borrow has ended.
    pub fn show(&mut self, ui: &mut Ui, can_browse: bool, t: Text<'_>) -> bool {
        let was_busy = self.busy();
        let mut browse = false;
        let response =
            egui::CollapsingHeader::new(RichText::new(t("Game screenshots and video")).strong())
                .id_salt("game_media")
                .show(ui, |ui| {
                    ui.label(t(
                        "Choose one visible game window and a save folder. No audio is recorded.",
                    ));
                    let idle = !self.busy();
                    ui.add_enabled_ui(idle, |ui| {
                        self.window_picker(ui, t);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(can_browse, Button::new(t("Choose folder…")))
                                .on_disabled_hover_text(t(
                                    "Finish the timing session before opening a folder dialog.",
                                ))
                                .clicked()
                            {
                                browse = true;
                            }
                            let path = self
                                .folder
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| t("No folder selected").to_owned());
                            ui.add(Label::new(&path).truncate()).on_hover_text(path);
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(t("Clip limit"));
                            for seconds in [10, 30, MAX_SECONDS] {
                                ui.selectable_value(
                                    &mut self.seconds,
                                    seconds,
                                    format!("{seconds} s"),
                                );
                            }
                            ui.weak(format!(
                                "MP4 · H.264 · ≤ 1920 × 1080 · ≤ {FPS} fps · {MAX_MIB} MiB"
                            ));
                        });
                        ui.weak(t(
                            "PNG keeps the window size. Maximum 10 MP and 8192 pixels per side.",
                        ));
                        ui.weak(t(
                            "Closing, minimizing or resizing the game discards an active clip.",
                        ));
                        let ready = self.ready();
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(ready, Button::new(t("Save screenshot (PNG)")))
                                .clicked()
                            {
                                self.start(Action::Screenshot);
                            }
                            if ui
                                .add_enabled(ready, Button::new(t("Record video (MP4)")))
                                .clicked()
                            {
                                self.start(Action::Video {
                                    seconds: self.seconds,
                                });
                            }
                        });
                    });
                    if let Some((bad, text)) = &self.feedback {
                        let color = if *bad {
                            ui.visuals().error_fg_color
                        } else {
                            ui.visuals().text_color()
                        };
                        ui.colored_label(color, text);
                    }
                });
        if response.body_response.is_none() {
            self.choices = None;
        }
        if !was_busy && self.busy() {
            ui.ctx().request_repaint();
        }
        browse
    }

    pub fn folder_picked(&mut self, result: Result<Option<PathBuf>>) {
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

    fn window_picker(&mut self, ui: &mut Ui, t: Text<'_>) {
        ui.horizontal_wrapped(|ui| {
            let label = if self.choices.is_some() {
                t("Refresh")
            } else {
                t("Choose window…")
            };
            if ui.button(label).clicked() {
                self.target = None;
                self.feedback = None;
                self.choices = match Choice::available() {
                    Ok(choices) => Some(choices),
                    Err(err) => {
                        self.feedback = Some((true, err.to_string()));
                        None
                    }
                };
            }
            if self.choices.is_some() {
                if ui.button(t("Cancel")).clicked() {
                    self.choices = None;
                }
            } else if let Some(target) = &self.target {
                let label = target.label();
                if ui.button(t("Clear")).clicked() {
                    self.target = None;
                }
                ui.add(Label::new(&label).truncate()).on_hover_text(label);
            } else {
                ui.weak(t("No window selected"));
            }
        });
        let Some(choices) = &self.choices else { return };
        if choices.is_empty() {
            ui.label(t("Restore a game window and refresh the list."));
        }
        let mut selected = None;
        ScrollArea::vertical()
            .id_salt("game_window_choices")
            .max_height(180.)
            .show(ui, |ui| {
                for (i, choice) in choices.iter().enumerate() {
                    let text = choice.label();
                    if ui
                        .add(Button::selectable(false, &text).truncate())
                        .on_hover_text(text)
                        .clicked()
                    {
                        selected = Some(i);
                    }
                }
            });
        if let Some(i) = selected
            && let Some(mut list) = self.choices.take()
        {
            match list.swap_remove(i).select() {
                Ok(target) => self.target = Some(target),
                Err(error) => self.feedback = Some((true, error.to_string())),
            }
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
    use crate::desktop::Desktop;
    use std::{fs, thread, time::Instant};

    #[test]
    fn close_finishes_video_and_cancels_pending_stills_before_updates_resume() -> Result<()> {
        for action in [Action::Video { seconds: 30 }, Action::Screenshot] {
            let folder = tempfile::tempdir()?;
            let mut app = Desktop::default();
            let ctx = Context::default();
            assert!(app.update_idle());
            app.game_media.job = Some(Job::synthetic(folder.path(), action)?);
            assert!(!app.update_idle());
            assert!(
                app.picker::<()>(|| panic!("Unexpected file dialog"))
                    .is_err()
            );

            let mut input = egui::RawInput::default();
            let root = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            root.events.push(egui::ViewportEvent::Close);
            let _ = ctx.run(input, |ctx| app.draw(ctx));
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.media_busy() {
                assert!(app.confirm_close && !app.allow_close);
                assert!(Instant::now() < deadline, "Pending media was not settled.");
                thread::sleep(Duration::from_millis(10));
                let _ = ctx.run(egui::RawInput::default(), |ctx| app.draw(ctx));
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
        let ctx = Context::default();
        app.game_media.job = Some(Job::failed_video(folder.path())?);
        let mut input = egui::RawInput::default();
        let root = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        root.events.push(egui::ViewportEvent::Close);
        let _ = ctx.run(input, |ctx| app.draw(ctx));
        assert!(!app.media_busy());
        assert!(app.notice.as_ref().is_some_and(|notice| notice.error));
        assert!(app.confirm_close && !app.allow_close);
        assert!(!app.update_idle());
        assert_eq!(fs::read_dir(folder.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn default_and_cancelled_picker_are_inert() {
        let mut state = State::default();
        let ctx = Context::default();
        let t = |s: &'static str| s;
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            assert!(state.poll(ctx, true, &t).is_none());
            state.status_bar(ctx, &t);
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(!state.show(ui, true, &t));
            });
        });
        assert!(!output.shapes.is_empty());
        state.folder_picked(Ok(None));
        state.start(Action::Screenshot);
        state.start(Action::Video { seconds: 30 });
        assert!(state.folder.is_none() && state.target.is_none() && state.choices.is_none());
        assert!(!state.busy() && !state.ready());
        state.choices = Some(Vec::new());
        assert!(state.poll(&ctx, false, &t).is_none());
        assert!(state.choices.is_none());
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
