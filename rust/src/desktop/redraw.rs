//! When the main window is drawn again without any input.
//!
//! The loop takes a turn several times a second, but drawing the whole window costs far more than
//! the rest of a turn. So a turn asks for it only after something on the screen has changed, and
//! less often while another window, such as the game, is in use.
use super::{Desktop, Page, STALLED};
use crate::{
    game_media::Status,
    overlay::{Readout, monitors::Monitors},
};
use std::time::{Duration, Instant};

/// Two and four turns of a busy loop: about eight and four times a second.
const IN_USE: Duration = Duration::from_millis(90);
const BEHIND: Duration = Duration::from_millis(230);

/// What the loop can change on the screen, apart from the readings. Clicks and keys draw the window
/// by themselves.
#[derive(PartialEq)]
struct Signs {
    page: Page,
    large_view: bool,
    notice: Option<Instant>,
    results: u64,
    jobs: (Option<&'static str>, [bool; 3]),
    /// The status, the kind of session and the frame rate in the sidebar.
    session: Option<(String, [bool; 4], Option<String>)>,
    hud: bool,
    picking: bool,
    /// Whether the exit prompt is open, and offers to give up on a stalled write.
    closing: Option<bool>,
    media: (Option<Status>, bool, bool, Option<(bool, String)>),
    updating: [bool; 2],
    /// The choices of the open companion menu.
    displays: Vec<String>,
}

impl Signs {
    fn of(app: &Desktop) -> Self {
        let (live, jobs) = (&app.live, &app.jobs);
        let session = || {
            let kind = [
                live.recording(),
                live.replaying(),
                live.monitoring(),
                live.switching(),
            ];
            let fps = live.readout.fps.map(|fps| format!("{fps:.1}"));
            (live.status(), kind, fps)
        };
        let displays = || {
            let monitors = Monitors::watch();
            monitors.lines().into_iter().map(|(line, _)| line).collect()
        };
        Self {
            page: app.page,
            large_view: app.large_view,
            notice: app.notice.as_ref().map(|notice| notice.created),
            results: app.redraw.results,
            jobs: (jobs.status(), [jobs.busy(), jobs.writing(), jobs.editing()]),
            session: live.busy().then(session),
            hud: live.hud,
            picking: app.picking(),
            closing: app.confirm_close.then(|| {
                app.close_wait
                    .is_some_and(|since| since.elapsed() >= STALLED)
            }),
            media: app.game_media.shown(),
            updating: [app.updates.pending(), app.updates.installing()],
            displays: app
                .designs
                .companion_menu
                .then(displays)
                .unwrap_or_default(),
        }
    }
}

struct Drawn {
    at: Instant,
    signs: Signs,
    readout: Option<Readout>,
}

#[derive(Default)]
pub(super) struct Redraw {
    /// How many results of workers have arrived. They can change anything.
    results: u64,
    drawn: Option<Drawn>,
}

impl Redraw {
    pub(super) fn result_arrived(&mut self) {
        self.results += 1;
    }
}

impl Desktop {
    /// Remembers what the window shows from now on.
    pub(super) fn note_drawn(&mut self, now: Instant) {
        self.redraw.drawn = Some(Drawn {
            at: now,
            signs: Signs::of(self),
            readout: self.shown_readout().cloned(),
        });
    }

    /// Whether the window shows something old and was not drawn a moment ago.
    pub(super) fn redraw_due(&self, in_use: bool, now: Instant) -> bool {
        let Some(drawn) = &self.redraw.drawn else {
            return true;
        };
        let pace = if in_use { IN_USE } else { BEHIND };
        now.saturating_duration_since(drawn.at) >= pace
            && (self.screenshot.is_some()
                || drawn.signs != Signs::of(self)
                || drawn.readout.as_ref() != self.shown_readout())
    }

    /// The other pages only show the frame rate, in the sidebar.
    fn shown_readout(&self) -> Option<&Readout> {
        let shown = self.large_view || matches!(self.page, Page::Capture | Page::Overlay);
        (shown && self.live.recording()).then_some(&self.live.readout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::picker::tests::{App, User};

    const TURN: Duration = Duration::from_millis(60);

    /// How often the window is drawn in three seconds of turns.
    fn drawn(app: &App) -> usize {
        let at = |app: &App| app.read(|app| app.redraw.drawn.as_ref().map(|drawn| drawn.at));
        (0..50)
            .filter(|_| {
                let before = at(app);
                app.pass(TURN);
                app.test.run_frame();
                before != at(app)
            })
            .count()
    }

    #[test]
    fn a_session_draws_the_window_at_its_own_pace_and_slower_behind_another_one() {
        let mut app = App::new(User::default());
        app.view.update(|window, _| window.activate_window());
        app.change(|app, cx| {
            app.select_page(Page::Capture);
            app.replay_open_run(None).unwrap();
            cx.notify();
        });
        drawn(&app);
        let in_use = drawn(&app);
        assert!((20..=30).contains(&in_use), "{in_use} times in 3 s");
        app.view.deactivate_window();
        drawn(&app);
        let behind = drawn(&app);
        assert!((9..=13).contains(&behind), "{behind} times in 3 s");
        // The loop itself goes on as before.
        assert!(app.read(|app| app.live.needs_repaint()));
    }

    #[test]
    fn nothing_is_drawn_while_the_screen_stays_the_same() {
        let folder = tempfile::tempdir().unwrap();
        let mut app = App::new(User::default());
        app.change(|app, cx| {
            app.select_page(Page::Overlay);
            app.preview_playback_at(12.).unwrap();
            cx.notify();
        });
        drawn(&app);
        assert_eq!(drawn(&app), 0, "a paused replay");
        // The page does not show the readings of a running one, only its status and frame rate.
        app.change(|app, cx| {
            app.live.stop();
            app.replay_open_run(None).unwrap();
            app.select_page(Page::Settings);
            cx.notify();
        });
        app.pass(TURN);
        app.test.run_frame();
        app.change(|app, cx| {
            let later = cx.background_executor().now() + Duration::from_secs(1);
            assert!(!app.redraw_due(true, later));
            app.live.readout.gpu_w = Some(300.);
            assert!(!app.redraw_due(true, later));
            app.live.readout.fps = Some(61.);
            assert!(app.redraw_due(true, later));
            app.live.stop();
        });
        // A write that takes long keeps the same status.
        let held = app.change(|app, _| {
            app.prefs.recordings = folder.path().to_owned();
            app.jobs.hold_save(1)
        });
        assert_ne!(drawn(&app), 0, "the status appears");
        assert_eq!(drawn(&app), 0, "a write in progress");
        drop(held);
        assert_ne!(drawn(&app), 0, "it has failed");
        assert!(app.read(|app| app.notice.as_ref().is_some_and(|notice| notice.error)));
        assert_eq!(drawn(&app), 0, "an error that stays");
        app.change(|app, _| app.inform("Done"));
        assert_ne!(drawn(&app), 0, "a message");
        app.change(|app, _| app.notice.as_mut().unwrap().created -= Duration::from_secs(10));
        assert_ne!(drawn(&app), 0, "that runs out");
        assert!(app.read(|app| app.notice.is_none()));
    }
}
