//! Desktop composition. Unsafe OS bindings stay in platform-specific backends.
mod analytics;
mod budgets;
mod crash;
mod cues;
mod dashboard;
mod designs;
mod exchange;
mod game_media;
mod game_profiles;
mod index;
mod input;
mod language;
mod library;
mod list;
mod live;
mod pacing;
mod picker;
mod playback;
mod range;
mod records;
mod redraw;
mod screenshots;
mod scrollbar;
mod series;
mod settings;
mod shell;
mod spacing;
mod startup;
pub(crate) mod ui;
mod updates;
#[cfg(test)]
mod workflows;

pub use designs::dashboards::Dashboard;
pub use settings::Appearance;
pub(crate) use settings::visual_preferences;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{
    model::{Session, Window},
    platform,
};
use live::Live;
use records::*;
use settings::{Preferences, Profile};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Library,
    Capture,
    Analysis,
    Compare,
    Sensors,
    Overlay,
    Pacer,
    Exchange,
    Settings,
}

impl Page {
    /// Alt+1 through Alt+9. Keep these stable when rearranging the tools.
    pub const ALL: [Self; 9] = [
        Self::Library,
        Self::Capture,
        Self::Analysis,
        Self::Compare,
        Self::Sensors,
        Self::Overlay,
        Self::Settings,
        Self::Pacer,
        Self::Exchange,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Capture => "Capture",
            Self::Analysis => "Analysis",
            Self::Compare => "Compare",
            Self::Sensors => "Sensors",
            Self::Overlay => "Overlay",
            Self::Pacer => "Pacer",
            Self::Exchange => "Share",
            Self::Settings => "Settings",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Library => "Record library",
            Self::Capture => "New capture",
            Self::Analysis => "Frame analysis",
            Self::Compare => "Compare runs",
            Self::Sensors => "Sensor history",
            Self::Overlay => "Overlay studio",
            Self::Pacer => "Frame pacer",
            Self::Exchange => "Share a run",
            Self::Settings => "Settings",
        }
    }
}

/// A write may take this long before the exit prompt offers to close without it.
const STALLED: Duration = Duration::from_secs(15);

struct Notice {
    text: String,
    error: bool,
    created: Instant,
    /// The files it names because they could not be opened.
    unopened: Vec<String>,
}

pub struct Desktop {
    shell: shell::Shell,
    prefs: Preferences,
    profile: Profile,
    game_profiles: game_profiles::Editor,
    updates: updates::Updates,
    shortcut_editor: Option<platform::Action>,
    shutdown_on_drop: bool,
    remember_appearance: bool,
    page: Page,
    records: Vec<Record>,
    current: Selection,
    pins: Vec<Selection>,
    next_id: Id,
    range: Option<Window>,
    analysis: Option<Analysis>,
    comparison: Option<analytics::Comparison>,
    charts: analytics::Charts,
    designs: designs::Designs,
    machine: Option<crate::system_info::Snapshot>,
    sensor_index: usize,
    power_offset: f64,
    library: index::Index,
    jobs: Jobs,
    live: Live,
    large_view: bool,
    pacer: pacing::Lab,
    exchange: exchange::State,
    series: series::Series,
    hotkeys: Option<platform::Hotkeys>,
    overlay_key: Option<platform::Hotkeys>,
    notice: Option<Notice>,
    export_dialog: Option<library::ExportDialog>,
    discard_record: Option<Id>,
    edit_dialog: Option<library::EditDetails>,
    screenshot: Option<screenshots::Request>,
    game_media: game_media::State,
    file_dialog: picker::Picker,
    redraw: redraw::Redraw,
    confirm_close: bool,
    allow_close: bool,
    close_wait: Option<Instant>,
    abandon_writes: bool,
    opaque: bool,
    recover_edits: bool,
}

impl Default for Desktop {
    /// Deterministic, no disk access, hardware discovery or process enumeration.
    fn default() -> Self {
        let demo = Record {
            id: 1,
            data: Arc::new(example()),
            path: None,
            example: true,
            unsaved: false,
            prior_version: false,
        };
        Self {
            shell: shell::Shell::default(),
            prefs: Preferences::default(),
            profile: Profile::default(),
            game_profiles: game_profiles::Editor::default(),
            updates: updates::Updates::default(),
            shortcut_editor: None,
            shutdown_on_drop: false,
            remember_appearance: false,
            page: Page::Analysis,
            records: vec![demo],
            current: Selection { record: 1, run: 0 },
            pins: Vec::new(),
            next_id: 2,
            range: None,
            analysis: None,
            comparison: None,
            charts: analytics::Charts::default(),
            designs: designs::Designs::default(),
            machine: None,
            sensor_index: 0,
            power_offset: 0.,
            library: index::Index::default(),
            jobs: Jobs::default(),
            live: Live::default(),
            large_view: false,
            pacer: pacing::Lab::default(),
            exchange: exchange::State::default(),
            series: series::Series::default(),
            hotkeys: None,
            overlay_key: None,
            notice: None,
            export_dialog: None,
            discard_record: None,
            edit_dialog: None,
            screenshot: None,
            game_media: game_media::State::default(),
            file_dialog: picker::Picker::default(),
            redraw: redraw::Redraw::default(),
            confirm_close: false,
            allow_close: false,
            close_wait: None,
            abandon_writes: false,
            opaque: false,
            recover_edits: false,
        }
    }
}

impl Desktop {
    fn with_paths(mut paths: Vec<PathBuf>, mode: OpenMode) -> Self {
        let mut this = Self::default();
        if paths.first().is_some_and(|p| p.as_os_str() == "--portable") {
            paths.remove(0);
            match std::env::current_exe() {
                Ok(exe) => this.profile = Profile::portable(&exe),
                Err(err) => {
                    this.fail(anyhow::Error::from(err).context("Could not locate the portable folder. Using standard defaults for this session"));
                    return this;
                }
            }
        }
        this.prefs = this.profile.defaults();
        match this.profile.load() {
            Ok(p) => {
                this.prefs = p;
                this.remember_appearance = true;
            }
            Err(e) => {
                this.fail(e.context("Could not read preferences. Using defaults for this session"))
            }
        }
        if mode == OpenMode::Compare && paths.is_empty() {
            this.inform("Pass one or more recordings after --compare to open a comparison.");
        } else {
            this.enqueue_paths_as(paths, mode);
        }
        this
    }
    /// Set the visible page without activating any live features.
    pub fn select_page(&mut self, page: Page) {
        if self.page == Page::Exchange && page != self.page {
            self.exchange.reset_preview();
        }
        if page == Page::Pacer
            && self.page != page
            && self.simulated_pair()
            && let Some(original) = self.pacer.source()
        {
            self.select(original);
        }
        self.page = page;
    }
    /// Select the theme for subsequent frames without writing a profile.
    pub fn set_appearance(&mut self, appearance: Appearance) {
        self.prefs.appearance = appearance;
    }

    fn scroll_to_top(&self) {
        self.shell.scroll.set_offset(Default::default());
    }

    fn navigate(&mut self, page: Page) {
        if page == Page::Library && self.page != page {
            self.refresh_library();
        }
        self.select_page(page);
    }
    fn simulated_pair(&self) -> bool {
        let data = &self.selected().data;
        data.metadata.contains_key("simulated_limit_fps")
            && data.runs.iter().all(crate::model::Run::is_synthetic)
    }
    fn selected_timing(&self) -> crate::model::Timing {
        if self.simulated_pair() {
            crate::model::Timing::Present
        } else {
            self.prefs.timing
        }
    }
    pub fn open_session(&mut self, session: Session) -> anyhow::Result<()> {
        anyhow::ensure!(
            session.runs.iter().any(|r| !r.frames.is_empty()),
            "No frame data to open"
        );
        self.insert(session, None, false, false);
        Ok(())
    }
    fn inform(&mut self, message: impl Into<String>) {
        self.notice = Some(Notice {
            text: message.into(),
            error: false,
            created: Instant::now(),
            unopened: Vec::new(),
        });
    }
    /// The same, unless the notice still names files that could not be opened. They may belong to
    /// the same batch, and nothing else tells about them.
    fn mention(&mut self, message: &str) {
        if self.notice.as_ref().is_none_or(|n| n.unopened.is_empty()) {
            self.inform(message);
        }
    }
    fn fail(&mut self, error: anyhow::Error) {
        self.notice = Some(Notice {
            text: format!("{error:#}"),
            error: true,
            created: Instant::now(),
            unopened: Vec::new(),
        });
    }
    /// Every file of a batch is a job of its own. One notice names all that failed.
    fn fail_to_open(&mut self, file: &Unopened) {
        let mut unopened = self.notice.take().map_or_else(Vec::new, |n| n.unopened);
        unopened.push(format!("{}: {}", format_path(&file.path), file.reason()));
        let text = if unopened.len() == 1 {
            file.to_string()
        } else {
            let count = unopened.len().to_string();
            let title = self
                .prefs
                .language
                .message("{} files could not be opened.", [count]);
            format!("{title}\n{}", unopened.join("\n"))
        };
        self.notice = Some(Notice {
            text,
            error: true,
            created: Instant::now(),
            unopened,
        });
    }
    fn selected(&self) -> &Record {
        self.find(self.current.record)
            .expect("selection refers to an open record")
    }
    fn find(&self, id: Id) -> Option<&Record> {
        self.records.iter().find(|r| r.id == id)
    }
    fn select(&mut self, s: Selection) {
        if !self
            .find(s.record)
            .is_some_and(|r| s.run < r.data.runs.len())
        {
            return;
        }
        if self.current != s {
            self.pacer.comparing = false;
            self.exchange.reset_preview();
            self.range = None;
            self.analysis = None;
            self.sensor_index = 0;
            self.current = s;
            self.charts.reset_run();
        }
    }
    fn insert(
        &mut self,
        session: Session,
        path: Option<PathBuf>,
        unsaved: bool,
        is_example: bool,
    ) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        let run = primary(&session);
        let example = is_example || session.runs.iter().any(crate::model::Run::is_synthetic);
        self.records.push(Record {
            id,
            data: Arc::new(session),
            path,
            example,
            unsaved,
            prior_version: false,
        });
        self.select(Selection { record: id, run });
        self.select_page(Page::Analysis);
        self.comparison = None;
        id
    }
    fn pin(&mut self, s: Selection) {
        self.pacer.comparing = false;
        if let Some(i) = self.pins.iter().position(|&p| p == s) {
            self.pins.remove(i);
        } else if self.pins.len() < 32 {
            self.pins.push(s);
        } else {
            self.inform("The comparison holds up to 32 runs.");
        }
        self.comparison = None;
    }
    fn save(&mut self, id: Id) {
        if let Some(r) = self.find(id) {
            let job = Job::Save(id, self.prefs.recordings.clone(), Arc::clone(&r.data));
            self.jobs.push(job);
        }
    }
    fn refresh_library(&mut self) {
        self.jobs
            .push(Job::Browse(self.library.start(&self.prefs.recordings)));
    }
    fn media_busy(&self) -> bool {
        self.game_media.busy()
    }

    fn open_dialog(&mut self, cx: &mut gpui::Context<Self>) {
        self.pick(platform::Pick::Data, cx, |app, path| {
            app.enqueue_paths(vec![path]);
        });
    }
    fn enqueue_paths(&mut self, paths: Vec<PathBuf>) {
        self.enqueue_paths_as(paths, OpenMode::Analyze);
    }
    fn enqueue_paths_as(&mut self, paths: Vec<PathBuf>, mode: OpenMode) {
        if paths.len() > index::MAX_BATCH {
            self.inform(format!(
                "Opening the first {} files. Import smaller groups for more.",
                index::MAX_BATCH
            ));
        }
        let mut batch = std::collections::HashSet::new();
        for p in paths.into_iter().take(index::MAX_BATCH) {
            // A double click asks twice before the first read has begun.
            if !batch.insert(p.clone()) || self.jobs.opening(&p, mode) {
                continue;
            }
            let previous = self
                .records
                .iter()
                .rev()
                .find(|r| !r.prior_version && r.path.as_ref() == Some(&p))
                .map(|r| Arc::clone(&r.data));
            self.jobs.push(Job::Open(p, previous, mode));
        }
    }
    fn dispatch(&mut self, result: anyhow::Result<Completed>) {
        self.redraw.result_arrived();
        match result {
            Ok(Completed::Exchange(result)) => self.exchange_result(*result),
            Ok(Completed::Machine(info)) => self.machine = Some(info),
            Ok(Completed::Measured(measurement)) => self.series_measured(measurement),
            Ok(Completed::Budgets(batch)) => self.charts.budgets.accept(batch),
            Ok(Completed::Template(design)) => self.preview_design(design),
            Ok(Completed::Opened(p, session, mode)) => {
                if let Some(record) = self
                    .records
                    .iter()
                    .find(|r| r.path.as_ref() == Some(&p) && Arc::ptr_eq(&session, &r.data))
                {
                    self.select(Selection {
                        record: record.id,
                        run: primary(&record.data),
                    });
                    self.select_page(Page::Analysis);
                } else {
                    if let Some(old) = self
                        .records
                        .iter_mut()
                        .rev()
                        .find(|r| !r.prior_version && r.path.as_ref() == Some(&p))
                    {
                        old.prior_version = true;
                        self.mention("Opened a new snapshot. The earlier copy and its pins remain in the workspace.");
                    }
                    self.insert(Arc::unwrap_or_clone(session), Some(p), false, false);
                }
                if mode == OpenMode::Compare {
                    let record = self.current.record;
                    for run in 0..self.selected().data.runs.len() {
                        let selection = Selection { record, run };
                        if !self.pins.contains(&selection) {
                            if self.pins.len() >= 32 {
                                self.mention("Comparing the first 32 runs. Other runs remain open in the workspace.");
                                break;
                            }
                            self.pin(selection);
                        }
                    }
                    self.select_page(Page::Compare);
                }
            }
            Ok(Completed::Listed(response)) => {
                if let Err(error) = self.library.accept(&self.prefs.recordings, response) {
                    self.fail(error);
                }
            }
            Ok(Completed::Edited(session)) => {
                if session.runs.is_empty() {
                    self.fail(anyhow::anyhow!("No runs remain after editing"));
                    return;
                }
                self.insert(session, None, true, false);
                self.inform("New record ready. Save a copy to keep it.");
            }
            Ok(Completed::Saved(id, p)) => {
                let mut message = format!("Saved {}", p.display());
                if let Some(record) = self.records.iter_mut().find(|r| r.id == id) {
                    if let Some(note) = crate::session_json::compatibility_note(&record.data) {
                        message = format!("{note} Saved {}", p.display());
                    }
                    if record.path.is_none() {
                        record.path = Some(p.clone());
                    }
                    record.unsaved = false;
                }
                self.inform(message);
                if self.page == Page::Library
                    && self.library.folder(&self.prefs.recordings) == self.prefs.recordings
                {
                    self.refresh_library();
                }
            }
            Ok(Completed::Exported(p)) => self.inform(format!("Exported {}", p.display())),
            Err(e) => match e.downcast::<Unopened>() {
                Ok(file) => self.fail_to_open(&file),
                Err(e) => self.fail(e),
            },
        }
    }
    fn global_action(&mut self, action: platform::Action, modal: bool) {
        match action {
            platform::Action::Capture if modal => self.blocked_shortcut(),
            platform::Action::Capture => self.capture_shortcut(),
            platform::Action::Overlay if self.opaque => (),
            platform::Action::Overlay => self.overlay_pressed(modal),
        }
    }
    fn handle_hotkeys(&mut self, modal: bool) {
        // What is pressed while a file dialog is open is meant for the dialog.
        let dropped = self.picking();
        while let Some(action) = self.hotkeys.as_ref().and_then(|keys| keys.poll()) {
            if !dropped {
                self.global_action(action, modal);
            }
        }
        while let Some(action) = self.overlay_key.as_ref().and_then(|keys| keys.poll()) {
            if !dropped {
                self.global_action(action, modal);
            }
        }
    }
    /// Whether a prompt or a file dialog waits for the user.
    fn modal(&self) -> bool {
        self.picking()
            || self.confirm_close
            || self.export_dialog.is_some()
            || self.edit_dialog.is_some()
            || self.discard_record.is_some()
    }

    /// Drive work from the UI thread even when Direct3D presentation is suspended.
    /// A close request may need an explicit response before the window can go away.
    fn tick(&mut self, closing: bool) -> bool {
        self.keep_settings(closing);
        if self.allow_close || self.drive_updates(closing) {
            return self.allow_close;
        }
        let closing_media = self.poll_media(closing);
        if closing && self.live.playback.is_some() {
            self.live.stop();
        }
        let unfinished = closing
            && (self.live.busy()
                || self.jobs.writing()
                || self.jobs.editing()
                || self.screenshot.is_some()
                || closing_media
                || self.records.iter().any(|r| r.unsaved)
                || self.edit_dialog.is_some()
                || self.profile.behind());
        if unfinished {
            self.confirm_close = true;
            self.live.cancel_handoff();
            if !self.live.recording() {
                self.live.stop();
            }
        }
        if let Some(result) = self.jobs.poll() {
            self.close_wait = None;
            self.abandon_writes = false;
            self.dispatch(result);
        }
        self.handle_hotkeys(self.modal() || closing);
        self.detect_game(closing);
        let minimized = self.live.minimized;
        if self.companion_open() {
            self.live.minimized = false;
        }
        self.advance_capture();
        self.live.minimized = minimized;
        if self.modal() || !self.large_view_available() {
            self.large_view = false;
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|n| !n.error && n.created.elapsed() > Duration::from_secs(9))
        {
            self.notice = None;
        }
        // The window's X also closes a prompt that has nothing left to wait for.
        closing && !unfinished && !self.install_on_exit()
    }
    fn update_hud(&mut self, focused: bool) {
        if !self.opaque && self.live.show_hud() {
            if let Err(error) = self.designs.show(
                focused,
                &self.prefs.layout,
                &self.live.readout,
                self.live.replaying(),
                self.live.hud_target(),
            ) {
                self.designs.hide();
                self.live.hud = false;
                self.live.stop_game_monitor();
                self.fail(error.context("Could not show the floating overlay"));
            }
        } else {
            self.designs.hide();
        }
    }
    // Never turn a timeout into implicit permission to discard a recording.
    // Offer an escape for a stalled write only while this prompt stays open.
    fn write_stalled(&mut self, waiting: bool, now: Instant) -> bool {
        if !waiting {
            self.close_wait = None;
            self.abandon_writes = false;
            return false;
        }
        now.saturating_duration_since(*self.close_wait.get_or_insert(now)) >= STALLED
    }
}
pub use analytics::{curves, report, synchronization};
#[cfg(feature = "preview")]
pub use screenshots::Preview;
pub use startup::launch;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_close_request_from_the_taskbar_makes_the_unsaved_prompt_visible() {
        let mut app = Desktop::default();
        app.insert(example(), None, true, true);
        app.live.minimized = true;
        assert!(!app.tick(true));
        assert!(app.confirm_close && !app.allow_close);
    }
    #[test]
    fn theme_switch_preserves_the_active_session() {
        let mut app = Desktop::default();
        app.preview_playback_at(12.).unwrap();
        let before = app.current;
        for choice in [Appearance::Light, Appearance::Dark] {
            app.set_appearance(choice);
            assert_eq!(app.prefs.appearance, choice);
            assert_eq!(app.current, before);
            assert!(app.live.replaying());
            assert_eq!(app.live.readout.elapsed_s, 12.);
        }
    }
    #[test]
    fn stalled_write_escape_is_delayed_explicit_and_reset_when_dismissed() {
        let mut app = Desktop::default();
        let now = Instant::now();
        assert!(!app.write_stalled(true, now));
        assert!(!app.write_stalled(true, now + Duration::from_secs(14)));
        assert!(app.write_stalled(true, now + Duration::from_secs(15)));
        assert!(!app.allow_close && !app.abandon_writes);
        app.abandon_writes = true;
        assert!(!app.write_stalled(false, now + Duration::from_secs(16)));
        assert!(!app.abandon_writes && !app.allow_close);
        assert!(!app.write_stalled(true, now + Duration::from_secs(80)));
    }

    #[test]
    fn demo_is_local_and_never_activates_integrations() {
        let app = Desktop::default();
        assert!(app.selected().example);
        assert_eq!(app.records.len(), 1);
        assert!(
            !app.live.busy()
                && !app.live.hud
                && !app.live.sensors
                && !app.live.hwinfo
                && !app.live.logical_cpu
                && !app.live.obs_enabled
        );
        assert!(app.hotkeys.is_none() && app.pins.is_empty() && !app.jobs.busy());
    }

    #[test]
    fn modal_shortcuts_can_only_stop_or_hide() {
        use platform::Action::{Capture, Overlay};
        let mut app = Desktop::default();
        app.prefs.source = settings::Source::Replay;
        app.prefs.delay_s = 20;
        app.global_action(Capture, true);
        app.global_action(Overlay, true);
        assert!(!app.live.busy() && !app.live.hud);
        app.global_action(Capture, false);
        app.global_action(Overlay, false);
        assert!(app.live.busy() && app.live.hud);
        assert!(
            app.picker::<()>(|| panic!("must not enter nested message loop"))
                .is_err()
        );
        app.global_action(Capture, true);
        app.global_action(Overlay, true);
        assert!(!app.live.busy() && !app.live.hud && !app.jobs.busy());
    }

    #[test]
    fn save_completion_updates_only_the_original_record() {
        let mut app = Desktop::default();
        let a = app.insert(example(), None, true, true);
        let b = app.insert(example(), None, true, true);
        app.dispatch(Ok(Completed::Saved(a, PathBuf::from("first.json"))));
        assert_eq!(app.current.record, b);
        assert!(app.find(b).unwrap().unsaved);
        assert!(!app.find(a).unwrap().unsaved);
    }

    /// Works through all jobs, as the loop does.
    fn finish_jobs(app: &mut Desktop) {
        let until = Instant::now() + Duration::from_secs(10);
        while app.jobs.busy() {
            assert!(Instant::now() < until);
            match app.jobs.poll() {
                Some(result) => app.dispatch(result),
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    }

    fn recording(title: &str) -> Session {
        Session {
            title: title.into(),
            runs: vec![crate::model::Run {
                frames: vec![Default::default()],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_second_click_on_open_does_not_open_the_file_twice() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("run.json");
        crate::storage::save_archive(&path, &recording("run")).unwrap();
        let mut app = Desktop::default();
        app.enqueue_paths(vec![path.clone()]);
        app.enqueue_paths(vec![path.clone()]);
        // Now the file is being read, or has just been.
        if let Some(result) = app.jobs.poll() {
            app.dispatch(result);
        }
        app.enqueue_paths(vec![path.clone()]);
        finish_jobs(&mut app);
        assert_eq!(
            app.records.len(),
            2,
            "the built-in example and one copy of the file"
        );
        assert!(app.records.iter().all(|record| !record.prior_version));
        assert!(app.notice.is_none());
        // Later it selects the open record, and a comparison can ask for the same file.
        app.select(Selection { record: 1, run: 0 });
        app.enqueue_paths(vec![path.clone()]);
        app.enqueue_paths_as(vec![path], OpenMode::Compare);
        finish_jobs(&mut app);
        assert_eq!((app.records.len(), app.current.record), (2, 2));
        assert_eq!(app.pins.len(), app.selected().data.runs.len());
    }

    #[test]
    fn every_file_of_a_batch_that_cannot_be_opened_is_named() {
        let folder = tempfile::tempdir().unwrap();
        let [first, second, good, third] =
            ["first.csv", "second.csv", "good.json", "third.json"].map(|n| folder.path().join(n));
        std::fs::write(&first, b"").unwrap();
        std::fs::write(&third, br#"{"runs":[]}"#).unwrap();
        crate::storage::save_archive(&good, &recording("before")).unwrap();
        let mut app = Desktop::default();
        app.enqueue_paths(vec![good.clone()]);
        finish_jobs(&mut app);
        std::fs::remove_file(&good).unwrap();
        crate::storage::save_archive(&good, &recording("after")).unwrap();

        app.enqueue_paths(vec![first.clone(), second, good, third]);
        finish_jobs(&mut app);
        assert_eq!(app.records.len(), 3, "the good one is a new snapshot");
        let notice = app.notice.take().unwrap();
        assert!(notice.error);
        let lines: Vec<&str> = notice.text.lines().collect();
        assert_eq!(lines[0], "3 files could not be opened.");
        for (line, name) in lines[1..]
            .iter()
            .zip(["first.csv", "second.csv", "third.json"])
        {
            let reason = line.strip_prefix(&format!("{name}: ")).unwrap();
            assert!(!reason.contains(name) && reason.len() > 5, "{line}");
        }
        // A new batch starts a new list, and a single file has its full path.
        app.enqueue_paths(vec![first.clone()]);
        finish_jobs(&mut app);
        let text = &app.notice.as_ref().unwrap().text;
        assert!(text.contains(&first.display().to_string()) && text.lines().count() == 1);
    }
}
