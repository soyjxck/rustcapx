//! Desktop composition. Unsafe OS bindings stay in platform-specific backends.
mod analytics;
mod budgets;
mod cues;
mod dashboard;
mod designs;
mod exchange;
#[cfg(windows)]
mod game_media;
mod game_profiles;
mod index;
mod language;
mod library;
mod live;
mod pacing;
mod playback;
mod records;
mod screenshots;
mod series;
mod settings;
mod spacing;
mod startup;
mod theme;
#[cfg(windows)]
mod updates;

pub use designs::dashboards::Dashboard;
pub use settings::Appearance;
pub(crate) use settings::visual_preferences;
pub(crate) use theme::option;

use egui::{
    Align, CentralPanel, Color32, Context, Frame, Key, Label, Layout, Margin, Modifiers, RichText,
    ScrollArea, SidePanel, TopBottomPanel, Ui, ViewportCommand,
};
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
use theme::*;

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

struct Notice {
    text: String,
    error: bool,
    created: Instant,
}

pub struct Desktop {
    prefs: Preferences,
    profile: Profile,
    game_profiles: game_profiles::Editor,
    #[cfg(windows)]
    updates: updates::Updates,
    applied_appearance: Option<Appearance>,
    remember_appearance: bool,
    fonts_active: bool,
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
    #[cfg(windows)]
    game_media: game_media::State,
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
            prefs: Preferences::default(),
            profile: Profile::default(),
            game_profiles: game_profiles::Editor::default(),
            #[cfg(windows)]
            updates: updates::Updates::default(),
            applied_appearance: None,
            remember_appearance: false,
            fonts_active: false,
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
            #[cfg(windows)]
            game_media: game_media::State::default(),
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
        });
    }
    fn fail(&mut self, error: anyhow::Error) {
        self.notice = Some(Notice {
            text: format!("{error:#}"),
            error: true,
            created: Instant::now(),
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
        #[cfg(windows)]
        {
            self.game_media.busy()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    fn picker<T>(&mut self, open: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
        anyhow::ensure!(
            !self.live.busy() && !self.media_busy(),
            "Stop the current session before opening a system file dialog. You can still drop a recording here."
        );
        let result = open();
        // The native picker runs a nested message loop. A shortcut pressed
        // there must never start a recording once the dialog has closed.
        self.handle_hotkeys(true);
        result
    }
    fn open_dialog(&mut self) {
        match self.picker(platform::open_file) {
            Ok(Some(path)) => self.enqueue_paths(vec![path]),
            Ok(None) => (),
            Err(e) => self.fail(e),
        }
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
            if !batch.insert(p.clone()) {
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
                        self.inform("Opened a new snapshot. The earlier copy and its pins remain in the workspace.");
                    }
                    self.insert(Arc::unwrap_or_clone(session), Some(p), false, false);
                }
                if mode == OpenMode::Compare {
                    let record = self.current.record;
                    for run in 0..self.selected().data.runs.len() {
                        let selection = Selection { record, run };
                        if !self.pins.contains(&selection) {
                            if self.pins.len() >= 32 {
                                self.inform("Comparing the first 32 runs. Other runs remain open in the workspace.");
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
            Err(e) => self.fail(e),
        }
    }
    fn global_action(&mut self, action: platform::Action, modal: bool) {
        match action {
            platform::Action::Capture if modal && self.live.busy() => self.live.stop(),
            platform::Action::Capture if !modal => {
                self.capture_shortcut();
            }
            platform::Action::Overlay if self.opaque => (),
            platform::Action::Overlay => self.overlay_pressed(modal),
            _ => (),
        }
    }
    fn handle_hotkeys(&mut self, modal: bool) {
        while let Some(action) = self.hotkeys.as_ref().and_then(|keys| keys.poll()) {
            self.global_action(action, modal);
        }
        while let Some(action) = self.overlay_key.as_ref().and_then(|keys| keys.poll()) {
            self.global_action(action, modal);
        }
    }
    fn modal(&self) -> bool {
        self.confirm_close
            || self.export_dialog.is_some()
            || self.edit_dialog.is_some()
            || self.discard_record.is_some()
    }
    fn handle_input(&mut self, ctx: &Context) {
        if self.large_view {
            self.large_view = !self.modal()
                && self.large_view_available()
                && !ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            return;
        }
        if self.modal() {
            return;
        }
        let dropped = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect::<Vec<_>>()
        });
        if !dropped.is_empty() {
            self.enqueue_paths(dropped);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::O)) {
            self.open_dialog();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S))
            && !self.jobs.writing()
            && matches!(
                self.page,
                Page::Analysis | Page::Library | Page::Sensors | Page::Compare
            )
        {
            self.save(self.current.record);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::E)) {
            self.start_export();
        }
        for (page, key) in Page::ALL.into_iter().zip([
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
            Key::Num9,
        ]) {
            if ctx.input_mut(|i| i.consume_key(Modifiers::ALT, key)) {
                self.navigate(page);
            }
        }
    }

    /// Red stands for a live session. A replay only reads a recording.
    fn session_color(&self, ui: &Ui) -> Color32 {
        let pal = colors(ui);
        if self.live.replaying() {
            pal.muted
        } else if self.live.monitoring() {
            pal.good
        } else {
            pal.red
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        ui.spacing_mut().item_spacing.y = 2.;
        brand(ui);
        ui.add_space(6.);
        let height = ((ui.available_height() - 72.) / Page::ALL.len() as f32 - 2.).clamp(43., 56.);
        for i in [0, 1, 2, 3, 4, 5, 7, 8, 6] {
            let page = Page::ALL[i];
            let item = nav_item(ui, page, self.page == page, height, lang);
            match page {
                Page::Capture if self.live.busy() => {
                    nav_live(ui, item.rect, self.session_color(ui))
                }
                Page::Compare if !self.pins.is_empty() => nav_count(ui, item.rect, self.pins.len()),
                _ => (),
            }
            if item
                .on_hover_text(format!("{}   Alt + {}", lang.text(page.label()), i + 1))
                .clicked()
            {
                self.navigate(page);
            }
        }
        if ui.available_height() >= 46. {
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                if self.live.busy() {
                    let caption = if self.live.replaying() {
                        lang.text("Replay")
                    } else {
                        lang.text("Live FPS")
                    };
                    rail_value(
                        ui,
                        &number(self.live.readout.fps, 1),
                        caption,
                        self.session_color(ui),
                    )
                    .on_hover_text(if self.live.replaying() {
                        lang.text("Frames per second in the replay")
                    } else {
                        lang.text("Frames per second in the current monitoring or capture session")
                    });
                } else {
                    let fps = self.prefs.target;
                    let digits = usize::from((fps.fract()).abs() >= 0.05);
                    rail_value(
                        ui,
                        &format!("{fps:.digits$}"),
                        lang.text("Ref. FPS"),
                        colors(ui).text,
                    )
                    .on_hover_text(lang.text(
                        "Frame budget for analysis and pacing simulations. No limit is applied.",
                    ));
                }
            });
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        let pal = colors(ui);
        ui.horizontal_centered(|ui| {
            let title = if self.page == Page::Capture && self.live.busy() {
                if self.live.replaying() {
                    lang.text("Offline replay")
                } else if self.live.monitoring() {
                    lang.text("Monitoring")
                } else {
                    lang.text("Recording")
                }
            } else {
                lang.text(self.page.title())
            };
            heading(
                ui,
                title,
                if ui.ctx().content_rect().width() < 1080. {
                    22.
                } else {
                    25.
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(mode) = appearance_button(ui, self.prefs.appearance, lang) {
                    self.choose_appearance(ui, mode);
                }
                if self.live.busy() {
                    let (title, tone) = if self.live.replaying() {
                        (lang.text("Stop replay"), Tone::Plain)
                    } else if self.live.switching() {
                        (lang.text("Cancel recording"), Tone::Stop)
                    } else if self.live.monitoring() {
                        (lang.text("Stop monitoring"), Tone::Stop)
                    } else {
                        (lang.text("Stop capture"), Tone::Stop)
                    };
                    if ui.add(tool(Glyph::Stop, title, tone)).clicked() {
                        self.live.stop();
                    }
                    badge(ui, &self.live.status(), self.session_color(ui));
                } else if self.page != Page::Capture
                    && ui
                        .add(tool(Glyph::Record, lang.text("New capture"), Tone::Primary))
                        .clicked()
                {
                    self.navigate(Page::Capture);
                }
                self.large_view_button(ui);
                if matches!(
                    self.page,
                    Page::Analysis | Page::Sensors | Page::Library | Page::Compare
                ) {
                    if ui
                        .add(tool(Glyph::Export, lang.text("Export…"), Tone::Plain))
                        .on_hover_text(lang.text("Ctrl + E"))
                        .clicked()
                    {
                        self.start_export();
                    }
                    if ui.available_width() > 118.
                        && ui
                            .add_enabled(
                                !self.jobs.writing(),
                                tool(Glyph::Save, lang.text("Save copy"), Tone::Plain),
                            )
                            .on_hover_text(
                                lang.text("Ctrl + S  ·  New file in your recordings folder"),
                            )
                            .clicked()
                    {
                        self.save(self.current.record);
                    }
                }
                if ui.available_width() > 156.
                    && ui
                        .add(tool(Glyph::Open, lang.text("Open record…"), Tone::Plain))
                        .on_hover_text(
                            lang.text(
                                "Ctrl + O, or drop CSV and JSON files anywhere in the window",
                            ),
                        )
                        .clicked()
                {
                    self.open_dialog();
                }
                // What is left between the title and the buttons. The page below stays put.
                if let Some(message) = self.jobs.status() {
                    let message = lang.text(message);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add_space(8.);
                        dot(ui, pal.neutral);
                        let text = RichText::new(message).size(13.).color(pal.muted);
                        ui.add(Label::new(text).truncate());
                    });
                }
            });
        });
    }

    /// Errors stay until someone dismisses them.
    fn show_notice(&mut self, ctx: &Context) {
        let Some(n) = &self.notice else {
            return;
        };
        let dismissed = toast(ctx, &n.text, n.error);
        if dismissed || (!n.error && n.created.elapsed() > Duration::from_secs(9)) {
            self.notice = None;
        }
    }

    /// Paint one frame. Headless tests call this method directly with synthetic records.
    pub fn draw(&mut self, ctx: &Context) {
        if self.applied_appearance.is_none() {
            setup(ctx);
        }
        if self.applied_appearance != Some(self.prefs.appearance) {
            self.prefs.appearance.apply(ctx);
            self.applied_appearance = Some(self.prefs.appearance);
        }
        if !self.fonts_active {
            self.fonts_active = activate_fonts(ctx);
        }
        let closing = ctx.input(|i| i.viewport().close_requested());
        // Polling consumes a completed job, including its error. If the user
        // asked to close while it was pending, show the result before exiting.
        let closing_media = closing && self.media_busy();
        #[cfg(windows)]
        {
            if closing {
                self.game_media.stop_for_exit();
            }
            let lang = self.prefs.language;
            let visible = self.page == Page::Capture && !self.large_view && !self.modal();
            if let Some(result) = self.game_media.poll(ctx, visible, &|s| lang.text(s)) {
                self.close_wait = None;
                self.abandon_writes = false;
                match result {
                    Ok(message) => self.inform(message),
                    Err(error) => self.fail(error),
                }
            }
        }
        if closing && self.live.playback.is_some() {
            self.live.stop();
        }
        if closing
            && !self.allow_close
            && (self.live.busy()
                || self.jobs.writing()
                || self.jobs.editing()
                || self.screenshot.is_some()
                || closing_media
                || self.records.iter().any(|r| r.unsaved)
                || self.edit_dialog.is_some())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if ctx.input(|i| i.viewport().minimized == Some(true)) {
                // A close request can come from the taskbar while the
                // confirmation prompt and any reason for it are invisible.
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
            self.confirm_close = true;
            self.live.cancel_handoff();
            if !self.live.recording() {
                self.live.stop();
            }
        }
        self.poll_screenshot(ctx);
        if let Some(result) = self.jobs.poll() {
            self.close_wait = None;
            self.abandon_writes = false;
            self.dispatch(result);
        }
        self.handle_hotkeys(self.modal() || closing || self.allow_close);
        self.live.minimized = ctx.input(|i| i.viewport().minimized == Some(true))
            && !closing
            && !self.modal()
            && self.screenshot.is_none();
        #[cfg(windows)]
        self.detect_game(ctx, closing);
        let minimized = self.live.minimized;
        if self.companion_open() {
            self.live.minimized = false;
        }
        self.advance_capture();
        self.live.minimized = minimized;
        self.handle_input(ctx);
        if self.jobs.busy() || self.live.needs_repaint() {
            ctx.request_repaint_after(Duration::from_millis(90));
        } else if self.notice.as_ref().is_some_and(|n| !n.error) {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        // Keep timers, shortcuts, background writes and the separate HUD
        // running without rebuilding hidden charts on every capture tick.
        if self.live.minimized {
            self.update_hud(ctx);
            return;
        }
        if self.large_view {
            self.draw_large_view(ctx);
            self.show_notice(ctx);
            self.update_hud(ctx);
            return;
        }
        let window = ctx.content_rect().size();
        let (compact, short) = (window.x < 1080., window.y < 700.);
        let margin: i8 = if short || compact { 10 } else { 14 };
        let edge = f32::from(margin);
        let rail = if compact { 82. } else { 86. };
        backdrop(ctx);
        #[cfg(windows)]
        self.game_media
            .status_bar(ctx, &|s| self.prefs.language.text(s));
        SidePanel::left("workspace")
            .resizable(false)
            .show_separator_line(false)
            .exact_width(rail + edge)
            .frame(Frame::new().inner_margin(Margin {
                left: margin,
                top: margin,
                bottom: margin,
                right: 0,
            }))
            .show(ctx, |ui| {
                let area = ui.max_rect();
                ui.painter().rect_filled(area, 24, for_context(ctx).panel);
                Frame::new()
                    .inner_margin(Margin::symmetric(7, 8))
                    .show(ui, |ui| {
                        ui.set_width(rail - 14.);
                        self.sidebar(ui);
                    });
            });
        TopBottomPanel::top("header")
            .show_separator_line(false)
            .exact_height(36. + edge * 2.)
            .frame(Frame::new().inner_margin(Margin::symmetric(margin, 0)))
            .show(ctx, |ui| self.header(ui));
        CentralPanel::default().frame(Frame::new()).show(ctx, |ui| {
            // Keep the scroll bar in the outer margin rather than over the charts.
            let width = (ui.available_width() - 2. * edge).max(0.);
            let space = Margin {
                left: margin,
                right: 0,
                top: 0,
                bottom: margin,
            };
            ScrollArea::vertical()
                .id_salt(("page", self.page))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    Frame::new().inner_margin(space).show(ui, |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 10.;
                        match self.page {
                            Page::Capture => self.capture_page(ui),
                            Page::Library => self.library_page(ui),
                            Page::Analysis => self.analysis_page(ui),
                            Page::Compare => self.compare_page(ui),
                            Page::Sensors => self.sensor_page(ui),
                            Page::Overlay => self.overlay_page(ui),
                            Page::Pacer => self.pacer_page(ui),
                            Page::Exchange => self.exchange_page(ui),
                            Page::Settings => self.settings_page(ui),
                        }
                    });
                });
        });
        self.show_notice(ctx);
        if self.confirm_close {
            self.exit_prompt(ctx);
        } else if self.export_dialog.is_some() {
            self.export_prompt(ctx);
        } else if self.edit_dialog.is_some() {
            self.edit_prompt(ctx);
        } else if let Some(id) = self.discard_record {
            self.discard_prompt(ctx, id);
        }
        if !self.modal() && ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            drop_target(ctx, self.prefs.language);
        }
        self.update_hud(ctx);
    }

    fn update_hud(&mut self, ctx: &Context) {
        self.update_companion(ctx);
        if !self.opaque && self.live.show_hud() {
            if let Err(error) = self.designs.show(
                ctx,
                &self.prefs.layout,
                &self.live.readout,
                self.live.replaying(),
                #[cfg(windows)]
                self.live.hud_target(),
            ) {
                self.designs.hide();
                self.live.hud = false;
                self.live.stop_game_monitor();
                self.fail(error.context("Could not show the floating overlay"));
                ctx.request_repaint();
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
        now.saturating_duration_since(*self.close_wait.get_or_insert(now))
            >= Duration::from_secs(15)
    }

    fn exit_prompt(&mut self, ctx: &Context) {
        let pal = for_context(ctx);
        let stalled = self.write_stalled(
            !self.live.busy()
                && (self.jobs.writing() || self.screenshot.is_some() || self.media_busy()),
            Instant::now(),
        );
        // Choices of one width below each other. Their labels differ too much for a tidy row.
        let choose = |ui: &mut Ui, button: egui::Button<'static>| {
            ui.add_sized([ui.available_width(), 32.], button).clicked()
        };
        let frame = panel_frame(for_context(ctx)).inner_margin(20);
        let response = egui::Modal::new("exit_prompt".into()).frame(frame).show(ctx, |ui| {
            ui.set_width(400.);
            if self.live.busy() {
                section(ui, "A session is in progress");
                small(ui, "Stop to finish the session before closing. Monitor-only sessions discard their frames.");
                ui.add_space(4.);
                if choose(ui, action(ui, "Stop and finish")) {
                    self.live.stop();
                }
            } else if self.jobs.writing() || self.screenshot.is_some() || self.media_busy() {
                section(ui, "Finishing file operations");
                ui.horizontal_wrapped(|ui| {
                    dot(ui, pal.gold);
                    small(ui, "Keep the window open until pending files have been written.");
                });
                if stalled {
                    ui.colored_label(pal.red, "Closing now can lose pending recordings, edits and exports. A file being sent may still arrive.");
                    ui.checkbox(&mut self.abandon_writes, "I accept losing unsaved data");
                    let close = ui.add_enabled_ui(self.abandon_writes, |ui| {
                        choose(ui, secondary("Close without finishing"))
                    });
                    if close.inner {
                        self.allow_close = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
            } else {
                let dirty = self.records.iter().filter(|r| r.unsaved).map(|r| r.id).collect::<Vec<_>>();
                if dirty.is_empty() && self.edit_dialog.is_none() && !self.jobs.editing() {
                    section(ui, "Ready to close");
                    if choose(ui, action(ui, "Close RustCapX")) {
                        self.allow_close = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                } else {
                    section(ui, "Keep unsaved changes?");
                    small(ui, "Closing now discards unsaved copies and pending edits. Original records are unchanged.");
                    if self.jobs.editing() {
                        small(ui, "An edit is still in progress. Wait to save its result.");
                    }
                    ui.add_space(4.);
                    if !dirty.is_empty() && choose(ui, action(ui, "Save unsaved records")) {
                        for id in dirty {
                            self.save(id);
                        }
                    }
                    if choose(ui, secondary("Discard changes and close")) {
                        self.allow_close = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                if let Some(n) = &self.notice
                    && n.error
                {
                    ui.colored_label(pal.red, &n.text);
                }
            }
            if choose(ui, secondary("Return to workspace")) {
                self.confirm_close = false;
            }
        });
        if response.should_close() {
            self.confirm_close = false;
        }
        if !self.confirm_close {
            self.write_stalled(false, Instant::now());
        }
    }
}
pub use startup::launch;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_close_request_from_the_taskbar_makes_the_unsaved_prompt_visible() {
        let ctx = Context::default();
        let mut app = Desktop::default();
        app.records[0].unsaved = true;
        let mut raw = egui::RawInput::default();
        let window = raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        window.minimized = Some(true);
        window.events.push(egui::ViewportEvent::Close);
        let result = ctx.run(raw, |ctx| app.draw(ctx));
        let commands = &result.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(app.confirm_close && !app.allow_close);
        assert!(commands.contains(&ViewportCommand::CancelClose));
        assert!(commands.contains(&ViewportCommand::Minimized(false)));
        assert!(commands.contains(&ViewportCommand::Focus));
    }

    #[test]
    fn windows_theme_changes_preserve_the_selected_palette_and_the_active_session() {
        let ctx = Context::default();
        let mut app = Desktop::default();
        app.prefs.source = settings::Source::Replay;
        app.prefs.delay_s = 60;
        app.toggle_capture();
        for choice in [Appearance::Dark, Appearance::Light, Appearance::Dark] {
            app.set_appearance(choice);
            let dark = choice == Appearance::Dark;
            let title = if dark {
                egui::SystemTheme::Dark
            } else {
                egui::SystemTheme::Light
            };
            for (index, system) in [egui::Theme::Dark, egui::Theme::Light]
                .into_iter()
                .enumerate()
            {
                let raw = egui::RawInput {
                    system_theme: Some(system),
                    ..Default::default()
                };
                let frame = ctx.run(raw, |ctx| app.draw(ctx));
                let commands = &frame.viewport_output[&egui::ViewportId::ROOT].commands;
                assert_eq!(
                    commands.contains(&ViewportCommand::SetTheme(title)),
                    index == 0
                );
                assert_eq!(
                    ctx.style().visuals.panel_fill,
                    crate::palette::palette(dark).base
                );
                assert!(app.live.busy());
                #[cfg(debug_assertions)]
                assert!(!ctx.style().debug.show_unaligned);
            }
        }
    }

    /// Every text of one pass and the place it takes.
    fn labels(ctx: &Context, app: &mut Desktop, size: egui::Vec2) -> Vec<(String, egui::Rect)> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| app.draw(ctx));
        let texts = output.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(text) => {
                let place = s.shape.visual_bounding_rect();
                Some((text.galley.text().to_owned(), place))
            }
            _ => None,
        });
        texts.collect()
    }

    #[test]
    fn the_window_frame_fits_the_smallest_window_on_every_page() {
        let size = egui::vec2(940., 640.);
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        for (live, page) in Page::ALL.iter().flat_map(|&p| [(false, p), (true, p)]) {
            let ctx = Context::default();
            let mut app = Desktop::default();
            if live {
                // A session puts its state and a stop button beside the others.
                app.prefs.source = settings::Source::Replay;
                app.prefs.delay_s = 60;
                app.toggle_capture();
                assert!(app.live.busy());
            }
            app.select_page(page);
            let _ = labels(&ctx, &mut app, size);
            let found = labels(&ctx, &mut app, size);
            let (side, rest): (Vec<_>, Vec<_>) = found.iter().partition(|(_, r)| r.max.x < 94.);
            for label in ["RustCapX", "Settings", "Pacer", "Share"] {
                let mut hits = side.iter().filter(|(text, _)| text == label);
                assert!(
                    hits.any(|(_, r)| window.contains_rect(*r)),
                    "{label} on {page:?}: {side:?}"
                );
            }
            if !live {
                assert!(
                    rest.iter()
                        .any(|(s, r)| s == "Open record…" && window.contains_rect(*r)),
                    "Missing open action on {page:?}"
                );
            }
            let header: Vec<_> = rest.iter().filter(|(_, r)| r.max.y < 50.).collect();
            assert!(!header.is_empty(), "{page:?}");
            for (i, a) in header.iter().enumerate() {
                assert!(window.contains_rect(a.1), "{page:?}: {a:?}");
                for b in &header[i + 1..] {
                    assert!(!a.1.intersects(b.1), "{page:?}: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn a_notice_floats_above_the_page_and_moves_nothing() {
        let size = egui::vec2(940., 640.);
        let ctx = Context::default();
        let mut app = Desktop::default();
        // Scroll bars fade in over several passes.
        for _ in 0..20 {
            let _ = labels(&ctx, &mut app, size);
        }
        let before = labels(&ctx, &mut app, size);
        app.fail(anyhow::anyhow!("Could not write the file"));
        // A floating area only measures itself in its first pass.
        let _ = labels(&ctx, &mut app, size);
        let after = labels(&ctx, &mut app, size);
        assert!(before.iter().all(|label| after.contains(label)));
        for label in ["Could not write the file", "Dismiss"] {
            let place = after.iter().find(|(text, _)| text == label);
            let (_, place) = place.expect("the message is visible");
            assert!(place.max.x < size.x && place.max.y < size.y, "{place:?}");
        }
        assert!(app.notice.is_some(), "an error waits for the user");
    }

    #[test]
    fn hovering_files_are_welcome_unless_a_prompt_is_open() {
        let ctx = Context::default();
        let hover = |app: &mut Desktop| {
            let input = egui::RawInput {
                hovered_files: vec![egui::HoveredFile::default()],
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| app.draw(ctx));
            output.shapes.iter().any(|s| match &s.shape {
                egui::Shape::Text(text) => text.galley.text() == "Drop to open",
                _ => false,
            })
        };
        let mut app = Desktop::default();
        assert!(hover(&mut app));
        app.start_export();
        assert!(!hover(&mut app));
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

    #[test]
    fn every_page_can_render_offline_without_graphics_or_live_providers() {
        let ctx = Context::default();
        let mut app = Desktop::default();
        for page in Page::ALL {
            app.select_page(page);
            let data = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1090., 720.),
                )),
                ..Default::default()
            };
            let output = ctx.run(data, |ctx| app.draw(ctx));
            assert!(!output.shapes.is_empty(), "{page:?}");
            assert!(!app.live.busy() && !app.jobs.busy());
        }
    }

    #[test]
    fn paused_record_playback_is_available_on_both_pages_without_any_live_provider() {
        let mut app = Desktop::default();
        app.preview_playback_at(12.).unwrap();
        let ctx = Context::default();
        for page in [Page::Capture, Page::Overlay] {
            app.select_page(page);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(940., 640.),
                )),
                ..Default::default()
            };
            let result = ctx.run(input, |ctx| app.draw(ctx));
            assert!(!result.shapes.is_empty());
            assert_eq!(app.live.readout.elapsed_s, 12.);
            assert!(app.live.replaying() && !app.jobs.busy());
            assert!(!app.live.needs_repaint() && !app.live.hud);
        }
    }

    #[test]
    fn detailed_views_fit_compact_windows_and_do_not_open_live_providers() {
        let mut app = Desktop::default();
        let ctx = Context::default();
        for open in [
            Desktop::show_report,
            Desktop::show_graphs,
            Desktop::show_budgets,
            Desktop::show_sync,
            Desktop::show_consistency,
        ] {
            open(&mut app);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(940., 640.),
                )),
                ..Default::default()
            };
            let result = ctx.run(input, |ctx| app.draw(ctx));
            assert!(!result.shapes.is_empty());
            assert!(
                result
                    .shapes
                    .iter()
                    .all(|shape| shape.clip_rect.is_finite())
            );
            assert!(!app.live.busy() && !app.jobs.busy() && app.hotkeys.is_none());
        }
    }
}
