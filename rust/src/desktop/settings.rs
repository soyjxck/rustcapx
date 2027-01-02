use super::Desktop;
use super::game_profiles::GameProfile;
use super::input::{commit_field, slider};
use super::language::Language;
use super::library::library_tip;
use super::ui::*;
use crate::model::Timing;
use crate::{overlay, pace_lab, platform, storage};
use anyhow::{Context as _, Result, ensure};
use gpui::{
    ClipboardItem, ClipboardKind, Context, Div, ElementId, FontWeight, SharedString, Stateful,
    prelude::*,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A settings file with more bytes is neither read nor written.
const MAX_BYTES: usize = 1_048_576;
const TARGET_FPS: std::ops::RangeInclusive<f64> = 1.0..=1000.0;
const SENSOR_MS: std::ops::RangeInclusive<u64> = 250..=5000;
/// A change is saved once it has rested for this long. A slider passes through many values.
const REST: Duration = Duration::from_millis(600);
/// How often to try before the user hears about it. Another program can hold the file for a moment.
const ATTEMPTS: u32 = 3;

/// The desktop uses an explicit choice independent of the OS and of HUD designs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Light,
    #[default]
    Dark,
}

impl Appearance {
    /// Theme branding is independent of saved appearance keys and CLI flags.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Light => "Hibiki Daylight",
            Self::Dark => "Hibiki Dusk",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Source {
    #[default]
    Native,
    PresentMon,
    Replay,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::Native => "Native Windows",
            Self::PresentMon => "PresentMon",
            Self::Replay => "Example replay",
        }
    }
}

/// The choices RustCapX remembers. [`Profile::keep`] saves every change of them, whichever page it
/// was made on. Saving combination choices never registers global hotkeys. Sampling,
/// live feeds and overlay visibility also require a fresh opt-in at launch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub appearance: Appearance,
    pub zoom: Zoom,
    pub language: Language,
    #[cfg(windows)]
    pub updates: super::updates::Mode,
    pub recordings: PathBuf,
    pub presentmon: Option<PathBuf>,
    pub source: Source,
    pub duration_s: u64,
    pub delay_s: u64,
    pub sensor_ms: u64,
    pub pc_latency: bool,
    pub capture_sounds: bool,
    pub auto_target: bool,
    pub show_hud_recording: bool,
    pub attach_system: bool,
    pub shortcuts: platform::Shortcuts,
    pub game_shortcut: bool,
    pub target: f64,
    pub timing: Timing,
    pub layout: overlay::Layout,
    // Managed separately. Saving global settings must never overwrite a profile edit.
    #[serde(skip_serializing)]
    pub game_profiles: Vec<GameProfile>,
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| std::env::temp_dir().join("RustCapX"))
}

fn settings_file() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".config"))
        .join("RustCapX")
        .join("preferences.json")
}

/// A portable launch keeps all default paths beside the program. Do not inherit
/// executable choices from a removable drive or from a colleague's profile.
#[derive(Debug)]
pub(super) struct Profile {
    pub file: PathBuf,
    portable_dir: Option<PathBuf>,
    /// This session has read the file or written it. Until then it runs on defaults, which must
    /// not replace the settings in there.
    loaded: Cell<bool>,
    // Bounded snapshot for the first save after an upgrade. Never
    // write into an earlier release's settings file.
    inherited: RefCell<Option<Vec<u8>>>,
    changes: RefCell<Changes>,
}

/// What a session has changed since it read its settings.
#[derive(Debug, Default)]
struct Changes {
    /// The value of each setting in the file, or the one that only this session uses. Any other
    /// value is a change to save. `None` before [`Profile::load`], so that no test or preview
    /// writes into the settings of the user.
    known: Option<Map<String, Value>>,
    /// The choices at the last look and since when they have been like this.
    seen: Option<(Instant, Preferences)>,
    waiting: bool,
    failures: u32,
}

impl Changes {
    fn from(prefs: &Preferences) -> Result<Self> {
        Ok(Self {
            known: Some(entries(prefs)?),
            ..Self::default()
        })
    }
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            file: settings_file(),
            portable_dir: None,
            loaded: Cell::new(false),
            inherited: RefCell::default(),
            changes: RefCell::default(),
        }
    }
}

impl Profile {
    pub fn portable(executable: &Path) -> Self {
        let root = executable.with_file_name("RustCapX-Data");
        Self {
            file: root.join("preferences.json"),
            portable_dir: Some(root),
            loaded: Cell::new(false),
            inherited: RefCell::default(),
            changes: RefCell::default(),
        }
    }

    pub fn defaults(&self) -> Preferences {
        Preferences {
            recordings: self.default_recordings(),
            ..Preferences::default()
        }
    }

    fn default_recordings(&self) -> PathBuf {
        match &self.portable_dir {
            Some(dir) => recording_library(dir, ["RustCap-Data", "CapFrameX-Data"]),
            None => recording_library(
                &home().join("Documents/RustCapX"),
                ["RustCap", "CapFrameX Rust"],
            ),
        }
    }

    fn read_previous(&self) -> Result<Option<Vec<u8>>> {
        let Some(folder) = self.file.parent() else {
            return Ok(None);
        };
        let previous = match folder.file_name().and_then(|name| name.to_str()) {
            Some("RustCapX-Data") if self.portable_dir.is_some() => {
                ["RustCap-Data", "CapFrameX-Data"]
            }
            Some("RustCapX") if self.portable_dir.is_none() => ["RustCap", "CapFrameX-Rust"],
            _ => return Ok(None),
        };
        for name in previous {
            let path = folder.with_file_name(name).join("preferences.json");
            if let Some(json) = Self::read_at(&path)? {
                return Ok(Some(json));
            }
        }
        Ok(None)
    }

    pub fn load(&self) -> Result<Preferences> {
        self.loaded.set(false);
        self.inherited.take();
        // What the session runs on if the file is missing or cannot be read.
        self.changes.replace(Changes::from(&self.defaults())?);
        let (json, inherited) = if let Some(json) = Self::read_at(&self.file)? {
            (json, false)
        } else if let Some(json) = self.read_previous()? {
            (json, true)
        } else {
            return Ok(self.defaults());
        };
        let mut settings = Preferences::parse(&json)?;
        if self.portable_dir.is_some() {
            settings.recordings = self.default_recordings();
            settings.presentmon = None;
        } else {
            // Saving only a theme, hotkey or layout leaves out the library path.
            // Follow the old library in that case, but respect any explicit path.
            #[derive(Deserialize)]
            struct Paths {
                recordings: Option<serde::de::IgnoredAny>,
            }
            if serde_json::from_slice::<Paths>(&json)?.recordings.is_none() {
                settings.recordings = self.default_recordings();
            }
        }
        if inherited {
            self.inherited.replace(Some(json));
        } else {
            self.loaded.set(true);
        }
        self.changes.replace(Changes::from(&settings)?);
        Ok(settings)
    }

    /// Saves what has changed, and nothing else: another window or a newer version may have
    /// written the rest. The last call before the exit does not wait for a change to rest.
    fn keep(&self, prefs: &Preferences, now: Instant, ending: bool) -> Result<()> {
        let changed = {
            let mut changes = self.changes.borrow_mut();
            let Changes {
                known: Some(known),
                seen,
                waiting,
                failures,
            } = &mut *changes
            else {
                return Ok(());
            };
            if seen.as_ref().is_none_or(|(_, seen)| seen != prefs) {
                *seen = Some((now, prefs.clone()));
                *waiting = true;
                *failures = 0;
            }
            let rested = seen.as_ref().is_some_and(|(since, _)| {
                now.saturating_duration_since(*since) >= REST * (*failures + 1)
            });
            if !*waiting || !(ending || rested && *failures < ATTEMPTS) {
                return Ok(());
            }
            entries(prefs).map(|mut changed| {
                changed.retain(|name, value| known.get(name) != Some(&*value));
                changed
            })
        };
        let saved = changed.and_then(|mut changed| {
            if self.portable_dir.is_some() {
                drop_paths(&mut changed);
            }
            if changed.is_empty() {
                Ok(())
            } else {
                self.update(&changed)
            }
        });
        let mut changes = self.changes.borrow_mut();
        match saved {
            Ok(()) => {
                changes.waiting = false;
                changes.failures = 0;
            }
            Err(error) => {
                changes.failures += 1;
                if ending || changes.failures == ATTEMPTS {
                    changes.failures = ATTEMPTS;
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// Whether the last changes could not be saved.
    pub(super) fn behind(&self) -> bool {
        self.changes.borrow().failures >= ATTEMPTS
    }

    /// Whether this session has read its settings and may save them.
    fn in_use(&self) -> bool {
        self.changes.borrow().known.is_some()
    }

    /// Leaves the choices of this moment to the session. Only what changes from here on is saved.
    fn accept(&self, prefs: &Preferences) -> Result<()> {
        if self.in_use() {
            self.changes.replace(Changes::from(prefs)?);
        }
        Ok(())
    }

    /// Saves global settings, the overlay layout included.
    pub fn save(&self, prefs: &Preferences) -> Result<()> {
        self.update(prefs)
    }

    /// Saves the overlay layout alone. Settings that a game profile chose for this session stay out
    /// of the file.
    pub(super) fn save_layout(&self, layout: &overlay::Layout) -> Result<()> {
        self.update(&BTreeMap::from([("layout", layout)]))
    }

    fn save_appearance(&self, choice: Appearance) -> Result<()> {
        self.update(&BTreeMap::from([("appearance", choice)]))
    }

    pub(super) fn save_zoom(&self, zoom: Zoom) -> Result<()> {
        self.update(&BTreeMap::from([("zoom", zoom)]))
    }

    #[cfg(windows)]
    pub(super) fn save_updates(&self, mode: super::updates::Mode) -> Result<()> {
        self.update(&BTreeMap::from([("updates", mode)]))
    }

    #[cfg(windows)]
    pub(super) fn is_portable(&self) -> bool {
        self.portable_dir.is_some()
    }

    /// Remember the explicitly chosen game key without turning on recording hotkeys.
    #[cfg(windows)]
    pub(super) fn save_game_shortcut(
        &self,
        enabled: bool,
        keys: platform::Shortcuts,
    ) -> Result<()> {
        let mut choice = BTreeMap::from([("game_shortcut", Value::Bool(enabled))]);
        if enabled {
            choice.insert("shortcuts", serde_json::to_value(keys)?);
        }
        self.update(&choice)
    }
    /// Merge individual changes without discarding settings from newer versions.
    fn update(&self, settings: &impl Serialize) -> Result<()> {
        let settings = object(settings)?;
        self.edit(|fields| {
            merge(fields, settings.clone());
            Ok(())
        })?;
        if let Some(known) = &mut self.changes.borrow_mut().known {
            known.extend(settings);
        }
        Ok(())
    }

    pub(super) fn edit(
        &self,
        change: impl FnOnce(&mut Map<String, Value>) -> Result<()>,
    ) -> Result<()> {
        if let Some(folder) = self.file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let _guard = storage::lock_preferences(&self.file)?;
        let mut fields = self.stored().with_context(|| {
            format!(
                "Could not save the settings. {} was left unchanged. Move it away and try again, \
                 or repair it and restart RustCapX",
                self.file.display()
            )
        })?;
        change(&mut fields)?;
        if self.portable_dir.is_some() {
            // Game names are labels. Never inherit a program or recording path.
            drop_paths(&mut fields);
        }
        let json = serde_json::to_vec_pretty(&fields)?;
        // The next start has to be able to read it.
        Preferences::parse(&json)?;
        storage::replace_settings(&self.file, &json)?;
        self.loaded.set(true);
        self.inherited.take();
        Ok(())
    }

    /// What the file holds now. Another version may have changed it since this session read it. An
    /// error keeps [`Self::update`] from replacing settings that this session does not know.
    fn stored(&self) -> Result<Map<String, Value>> {
        let Some(json) = Self::read_at(&self.file)? else {
            return match self.inherited.borrow().as_deref() {
                Some(json) => Ok(serde_json::from_slice(json)?),
                None => Ok(Map::new()),
            };
        };
        Preferences::parse(&json)?;
        ensure!(
            self.loaded.get(),
            "This session started with defaults instead of these settings"
        );
        Ok(serde_json::from_slice(&json)?)
    }

    /// The content of the file, or `None` before the first save.
    fn read_at(path: &Path) -> Result<Option<Vec<u8>>> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        // One byte too many is enough for `parse` to refuse it.
        let mut json = Vec::new();
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut json)?;
        Ok(Some(json))
    }
}

/// Through text, because a direct `Value` turns the `f32` 0.84 into 0.8399999737739563.
fn object(settings: &impl Serialize) -> Result<Map<String, Value>> {
    Ok(serde_json::from_slice(&serde_json::to_vec(settings)?)?)
}

/// The settings to compare and save, by name.
fn entries(prefs: &Preferences) -> Result<Map<String, Value>> {
    // Opening the editor completes a layout from another version. That alone is no change.
    let layout = prefs.layout.normalized();
    let mut entries = object(&Preferences {
        layout,
        ..prefs.clone()
    })?;
    if prefs.source == Source::Replay {
        // The example is for practice. The next start must not offer it in place of a recording.
        entries.remove("source");
    }
    Ok(entries)
}

/// A portable profile can move to another computer, where its paths mean nothing.
fn drop_paths(settings: &mut Map<String, Value>) {
    settings.remove("recordings");
    settings.remove("presentmon");
}

/// A rate as people write it, such as 59.94 for 60000/1001.
pub(super) fn rate_text(fps: f64) -> String {
    super::input::short(fps)
}

/// Reads a rate from a field. Most of Europe writes 59,94.
pub(super) fn read_rate(text: &str) -> Result<f64, String> {
    pace_lab::parse_rate(&text.replace(',', "."))
}

/// Keep existing libraries in place, preferring the newest one available.
fn recording_library(folder: &Path, previous: [&str; 2]) -> PathBuf {
    let current = folder.join("Recordings");
    if !current.exists() {
        for name in previous {
            let library = folder.with_file_name(name).join("Recordings");
            if library.is_dir() {
                return library;
            }
        }
    }
    current
}

/// Puts `new` over `old`, object by object. What only `old` has stays. A list is replaced as a
/// whole.
fn merge(old: &mut Map<String, Value>, new: Map<String, Value>) {
    if new.contains_key("shortcuts")
        && let Some(Value::Object(previous)) = old.get_mut("shortcuts")
    {
        for action in ["capture", "overlay"] {
            if let Some(Value::Object(binding)) = previous.get_mut(action) {
                // Both keys describe one choice. Keep any unrelated newer fields.
                binding.remove("function");
                binding.remove("letter");
            }
        }
    }
    for (key, value) in new {
        match (old.entry(key).or_insert(Value::Null), value) {
            (Value::Object(old), Value::Object(new)) => merge(old, new),
            (old, value) => *old = value,
        }
    }
}

pub(crate) fn visual_preferences(json: &[u8]) -> Result<(Appearance, f64, overlay::Layout)> {
    let prefs = Preferences::parse(json)?;
    Ok((prefs.appearance, prefs.target, prefs.layout))
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            zoom: Zoom::default(),
            language: Default::default(),
            #[cfg(windows)]
            updates: super::updates::Mode::default(),
            recordings: home().join("Documents").join("RustCapX").join("Recordings"),
            presentmon: None,
            source: Source::Native,
            duration_s: 20,
            delay_s: 0,
            sensor_ms: 500,
            pc_latency: false,
            capture_sounds: false,
            auto_target: false,
            show_hud_recording: false,
            attach_system: false,
            shortcuts: platform::Shortcuts::default(),
            game_shortcut: false,
            target: 120.,
            timing: Timing::Present,
            layout: overlay::Layout::graphite(),
            game_profiles: Vec::new(),
        }
    }
}

impl Preferences {
    fn validate(self) -> Result<Self> {
        self.shortcuts.validate()?;
        ensure!(
            self.recordings.is_absolute(),
            "Recordings directory must be an absolute path"
        );
        validate_capture(self.duration_s, self.delay_s, self.sensor_ms, self.target)?;
        GameProfile::validate_all(&self.game_profiles)?;
        if let Some(path) = &self.presentmon {
            ensure!(path.is_absolute(), "PresentMon requires an absolute path");
        }
        Ok(self)
    }

    fn parse(json: &[u8]) -> Result<Self> {
        ensure!(json.len() <= MAX_BYTES, "Preferences file exceeds 1 MiB");
        serde_json::from_slice::<Self>(json)
            .context("Invalid preferences")?
            .validate()
    }
}

pub(super) fn validate_capture(
    duration_s: u64,
    delay_s: u64,
    sensor_ms: u64,
    target: f64,
) -> Result<()> {
    ensure!(
        (1..=3600).contains(&duration_s) && delay_s <= 60,
        "Capture duration or delay is out of range"
    );
    ensure!(SENSOR_MS.contains(&sensor_ms), "Invalid sensor interval");
    ensure!(TARGET_FPS.contains(&target), "Invalid FPS target");
    Ok(())
}

// Options that cannot change the plan of an active recording.
#[derive(Clone, Copy)]
enum CaptureOption {
    Foreground,
    Sounds,
    ShowHud,
    AttachSystem,
    Sensors,
    Hwinfo,
    LogicalCpu,
    Obs,
}

impl CaptureOption {
    fn details(self, app: &mut Desktop) -> (&'static str, &'static str, &mut bool) {
        match self {
            Self::Foreground => (
                "Target the foreground window",
                "The capture shortcut selects the focused app on start. The Start button still uses the selected PID.",
                &mut app.prefs.auto_target,
            ),
            Self::Sounds => (
                "Capture sounds",
                "Play cues for the first frames, completed saves and recording errors.",
                &mut app.prefs.capture_sounds,
            ),
            Self::ShowHud => (
                "Show overlay during recordings",
                "Keep the external overlay visible when enabled. Leave off for baseline measurements.",
                &mut app.prefs.show_hud_recording,
            ),
            Self::AttachSystem => (
                "Attach system details",
                "Add CPU, GPU, memory, driver and Windows details to recordings when available. Review before sharing.",
                &mut app.prefs.attach_system,
            ),
            Self::Sensors => (
                "Read hardware sensors",
                "Include available CPU, memory and GPU data. AMD and Intel GPUs report only load and dedicated memory. No driver installation.",
                &mut app.live.sensors,
            ),
            Self::Hwinfo => (
                "Read HWiNFO",
                "Use an existing shared sensor feed. Enable sharing in HWiNFO first.",
                &mut app.live.hwinfo,
            ),
            Self::LogicalCpu => (
                "Logical CPU loads",
                "Read individual Windows processor counters for CPU tiles and heat maps.",
                &mut app.live.logical_cpu,
            ),
            Self::Obs => (
                "OBS text output",
                "Create a local text file for an OBS text source during recording. No network service.",
                &mut app.live.obs_enabled,
            ),
        }
    }

    fn set(self, app: &mut Desktop, enabled: bool) {
        if app.live.busy() {
            return;
        }
        *self.details(app).2 = enabled;
        if enabled && matches!(self, Self::Sensors | Self::Hwinfo) {
            app.live.use_rustburner(false);
        }
    }

    fn control(self, app: &mut Desktop, cx: &mut Context<Desktop>) -> Div {
        let lang = app.prefs.language;
        let editable = !app.live.busy();
        let (title, description, checked) = self.details(app);
        col()
            .gap_1()
            .child(toggle(
                title,
                lang.text(title),
                *checked,
                editable,
                cx,
                move |app, enabled| self.set(app, enabled),
            ))
            .child(label(lang.text(description), 12., colors(cx).muted))
    }
}

impl Desktop {
    fn system_panel(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let read = if self.machine.is_some() {
            "Refresh details"
        } else {
            "Read system details"
        };
        let mut controls = row()
            .flex_wrap()
            .child(heading(lang.text("This computer"), p))
            .child(button(
                "settings-machine",
                lang.text(read),
                false,
                !self.jobs.busy() && !self.live.busy(),
                cx,
                |app| {
                    if !app.jobs.busy() && !app.live.busy() {
                        app.jobs.push(super::records::Job::Machine);
                    }
                },
            ));
        let Some(m) = &self.machine else {
            return card(p).child(controls).child(label(
                lang.text("Read a local hardware summary on demand. Recordings only include hardware labels you choose."),
                13., p.muted,
            ));
        };
        controls = controls.child(button(
            "settings-clear-machine",
            lang.text("Clear"),
            false,
            true,
            cx,
            |app| app.machine = None,
        ));
        let mut details = Vec::new();
        let mut field = |name: &str, value: &str| {
            if !value.is_empty() {
                details.push(
                    row()
                        .child(label(name, 13., p.muted).w(px(164.)).flex_none())
                        .child(label(value, 13., p.text).flex_1().min_w(px(0.))),
                );
            }
        };
        field("CPU", &m.cpu);
        if let Some(logical) = m.logical_cpus {
            field(lang.text("Logical CPUs"), &logical.to_string());
        }
        for gpu in &m.gpus {
            field(lang.text("Display adapter"), gpu);
        }
        if let Some(bytes) = m.memory_bytes {
            field(
                "RAM",
                &format!("{:.1} GiB", bytes as f64 / (1u64 << 30) as f64),
            );
        }
        field(
            lang.text("Mainboard"),
            m.board.as_deref().unwrap_or_default(),
        );
        field(lang.text("OS"), m.os.as_deref().unwrap_or_default());
        card(p)
            .child(controls)
            .children(details)
            .children(m.notes.iter().map(|note| label(note, 13., p.muted)))
            .child(label(
                lang.text("Use Library → Edit to add selected hardware labels to a copy."),
                13.,
                p.muted,
            ))
    }

    pub(super) fn choose_folder(&mut self, cx: &mut Context<Self>) {
        self.pick(platform::Pick::Folder, cx, |app, folder| {
            app.prefs.recordings = folder;
            app.library.clear();
            app.refresh_library();
            app.remind_save();
        });
    }
    pub(super) fn choose_exe(&mut self, cx: &mut Context<Self>) {
        self.pick(platform::Pick::Program, cx, |app, path| {
            app.prefs.presentmon = Some(path);
            app.remind_save();
        });
    }
    /// Every chosen path is kept, except in portable mode.
    fn remind_save(&mut self) {
        if self.profile.portable_dir.is_some() {
            let lang = self.prefs.language;
            self.inform(lang.text("Portable mode uses changed paths for this session only."));
        }
    }

    /// Keeps what the user has changed in [`Preferences`]. The loop calls this all the time and
    /// once more with `ending` before the window closes or an update restarts RustCapX.
    pub(super) fn keep_settings(&mut self, ending: bool) {
        if let Err(error) = self.profile.keep(&self.prefs, Instant::now(), ending) {
            self.fail(error);
        }
    }

    /// Changes settings for this session only, as a game profile does.
    pub(super) fn change_for_session(
        &mut self,
        change: impl FnOnce(&mut Preferences),
    ) -> Result<()> {
        // Accepting a session preset replaces the baseline for future changes. Keep the
        // previous baseline and the user's edits until the file has been written.
        self.profile.keep(&self.prefs, Instant::now(), true)?;
        change(&mut self.prefs);
        self.profile.accept(&self.prefs)
    }
    pub(super) fn choose_appearance(&mut self, choice: Appearance) {
        if self.prefs.appearance == choice {
            return;
        }
        self.set_appearance(choice);
        if self.remember_appearance
            && let Err(error) = self.profile.save_appearance(choice)
        {
            self.fail(
                error.context(
                    self.prefs
                        .language
                        .text("The theme changed for this session. RustCapX could not save it."),
                ),
            );
        }
    }

    fn choose_language(&mut self, choice: Language) {
        if self.prefs.language != choice {
            match self.profile.update(&BTreeMap::from([("language", choice)])) {
                Ok(()) => self.prefs.language = choice,
                Err(error) => self
                    .fail(error.context(self.prefs.language.text("Could not save the language."))),
            }
        }
    }

    pub(super) fn settings_page(&mut self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let mut languages = row().flex_wrap().child(heading(lang.text("Language"), p));
        for (index, choice) in Language::ALL.into_iter().enumerate() {
            languages = languages.child(super::ui::choice(
                ("settings-language", index),
                choice.name(),
                lang == choice,
                true,
                cx,
                move |app| app.choose_language(choice),
            ));
        }
        let mut modes = row().flex_wrap().child(heading(lang.text("Appearance"), p));
        for (id, title, mode) in [
            ("settings-light", "Light", Appearance::Light),
            ("settings-dark", "Dark", Appearance::Dark),
        ] {
            modes = modes.child(
                choice(
                    id,
                    mode.name(),
                    self.prefs.appearance == mode,
                    true,
                    cx,
                    move |app| app.choose_appearance(mode),
                )
                .help(lang.text(title)),
            );
        }
        let modes = modes.child(label(
            lang.text("HUD colors are set separately in Overlay."),
            13.,
            p.muted,
        ));
        let page = col().w_full().flex_none().child(
            card(p)
                .child(languages)
                .child(modes)
                .child(self.zoom_choice(cx)),
        );
        #[cfg(windows)]
        let page = page.child(self.update_settings(cx));

        // Allow each column to occupy the full width when the window narrows.
        let column = || col().flex_grow(1.).flex_basis(px(475.)).min_w(px(0.));
        let preferences = column()
            .child(self.storage_preferences(cx))
            .child(self.shortcut_preferences(cx))
            .child(self.local_preferences(cx));
        let permissions = column()
            .child(self.session_permissions(cx))
            .child(self.capture_preferences(cx));
        page.child(self.game_profile_settings(cx))
            .child(
                row()
                    .w_full()
                    .flex_none()
                    .items_start()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(preferences)
                    .child(permissions),
            )
            .child(self.system_panel(cx))
    }

    fn storage_preferences(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let path = |title: &'static str, value: Option<&Path>, cx: &mut Context<Self>| {
            let text = value.map_or_else(
                || lang.text("Nothing selected").to_owned(),
                |path| path.display().to_string(),
            );
            let id = SharedString::from(format!("copy-{title}"));
            let copy = value.map(|_| copy_path(id, text.clone(), lang, cx));
            row()
                .flex_1()
                .min_w(px(0.))
                .child(
                    col()
                        .gap_1()
                        .flex_1()
                        .min_w(px(0.))
                        .child(label(lang.text(title), 14., p.text))
                        .child(
                            label(&text, 12., p.muted)
                                .id(title)
                                .truncate()
                                .tooltip(library_tip(text, p)),
                        ),
                )
                .children(copy)
        };
        let mut panel = card(p)
            .child(heading(lang.text("Storage and capture"), p))
            .child(
                row()
                    .child(path("Recordings", Some(&self.prefs.recordings), cx))
                    .child(button_with_context(
                        "settings-folder",
                        lang.text("Choose folder"),
                        false,
                        true,
                        cx,
                        Self::choose_folder,
                    )),
            )
            .child(
                row()
                    .child(path(
                        "PresentMon console  ·  optional",
                        self.prefs.presentmon.as_deref(),
                        cx,
                    ))
                    .child(button_with_context(
                        "settings-console",
                        lang.text("Choose file"),
                        false,
                        true,
                        cx,
                        Self::choose_exe,
                    )),
            );
        if self.prefs.presentmon.is_some() {
            panel = panel.child(row().child(button(
                "settings-forget",
                lang.text("Forget executable"),
                false,
                !self.live.busy(),
                cx,
                |app| {
                    if !app.live.busy() {
                        app.prefs.presentmon = None;
                        app.prefs.source = Source::Native;
                    }
                },
            )));
        }
        let target = self.prefs.target;
        let interval = self.prefs.sensor_ms;
        panel
            .child(
                row()
                    .flex_wrap()
                    .child(label(lang.text("Target FPS"), 14., p.text).w(px(136.)).help(lang.text("Frame budget for analysis and pacing simulations. No limit is applied.")))
                    .child(
                        slider(
                            "target-fps",
                            target,
                            *TARGET_FPS.start(),
                            *TARGET_FPS.end(),
                            0.5,
                            cx,
                            |app, fps| app.prefs.target = fps,
                        )
                        .named(lang.text("Target FPS")),
                    )
                    .child(commit_field(
                        "settings-fps",
                        rate_text(target),
                        (lang.text("Target FPS"), "1–1000 FPS"),
                        96.,
                        cx,
                        |app, value| {
                            if let Some(fps) = app.typed_rate(&value) {
                                app.prefs.target = fps;
                            }
                        },
                    ))
                    .child(label("FPS", 13., p.muted).w(px(32.))),
            )
            .child(label(
                lang.message(
                    "{} ms · Analysis, Compare and Pacer",
                    [format!("{:.3}", 1000. / target)],
                ),
                12.,
                p.muted,
            ))
            .child(
                row()
                    .flex_wrap()
                    .child(label(lang.text("Sensor interval"), 14., p.text).w(px(136.)).help(lang.text("Used on the next sensor capture.")))
                    .child(
                        slider(
                            "sensor-interval-ms",
                            interval as f64,
                            *SENSOR_MS.start() as f64,
                            *SENSOR_MS.end() as f64,
                            25.,
                            cx,
                            |app, ms| app.prefs.sensor_ms = ms as u64,
                        )
                        .named(lang.text("Sensor interval")),
                    )
                    .child(commit_field(
                        "settings-interval",
                        interval.to_string(),
                        (lang.text("Sensor interval"), "250–5000 ms"),
                        96.,
                        cx,
                        |app, value| {
                            if let Some(ms) = app.typed_whole(&value, SENSOR_MS) {
                                app.prefs.sensor_ms = ms;
                            }
                        },
                    ))
                    .child(label("ms", 13., p.muted).w(px(32.))),
            )
            .child(label(
                lang.text("Used on the next sensor capture."),
                12.,
                p.muted,
            ))
    }

    fn shortcuts_active(&self) -> bool {
        self.hotkeys.is_some() || self.overlay_key.is_some() || self.prefs.game_shortcut
    }

    fn edit_shortcuts(&mut self, change: impl FnOnce(&mut platform::Shortcuts)) {
        if self.shortcuts_active() || self.live.busy() {
            return;
        }
        let mut keys = self.prefs.shortcuts;
        change(&mut keys);
        match keys.validate() {
            Ok(()) => self.prefs.shortcuts = keys,
            Err(error) => self.fail(error),
        }
    }

    fn swap_shortcuts(&mut self) {
        self.edit_shortcuts(|keys| std::mem::swap(&mut keys.capture, &mut keys.overlay));
    }

    fn default_shortcuts(&mut self) {
        self.edit_shortcuts(|keys| *keys = platform::Shortcuts::default());
    }

    fn set_shortcut(&mut self, action: platform::Action, shortcut: platform::Shortcut) {
        self.edit_shortcuts(|keys| match action {
            platform::Action::Capture => keys.capture = shortcut,
            platform::Action::Overlay => keys.overlay = shortcut,
        });
    }

    fn shortcut_preferences(&mut self, cx: &mut Context<Self>) -> Div {
        use platform::Action::{Capture, Overlay};
        let lang = self.prefs.language;
        let p = colors(cx);
        let panel = card(p).child(heading(lang.text("Keyboard shortcuts"), p));
        #[cfg(windows)]
        let panel = if self.opaque {
            panel
        } else {
            panel.child(self.game_key_control(cx))
        };
        let active = self.shortcuts_active();
        let editable = !active && !self.live.busy();
        let hint = if active {
            "Turn off Game shortcut and Global hotkeys before editing."
        } else if self.live.busy() {
            "Finish the current session before editing the keys."
        } else {
            "Enable Global hotkeys each time you open RustCapX."
        };
        let keys = self.prefs.shortcuts;
        let mut bindings = row().flex_wrap();
        for (id, title, action, shortcut) in [
            ("settings-capture-key", "Capture", Capture, keys.capture),
            ("settings-overlay-key", "Overlay", Overlay, keys.overlay),
        ] {
            let open = self.shortcut_editor == Some(action) && editable;
            bindings = bindings.child(button(
                id,
                format!("{}  ·  {shortcut}", lang.text(title)),
                open,
                editable,
                cx,
                move |app| app.shortcut_editor = (!open).then_some(action),
            ));
        }
        let mut panel = panel
            .child(label(lang.text(hint), 12., p.muted))
            .child(bindings);
        if let Some(action) = self.shortcut_editor.filter(|_| editable) {
            let (shortcut, other) = match action {
                Capture => (keys.capture, keys.overlay),
                Overlay => (keys.overlay, keys.capture),
            };
            let mut modifiers = row().flex_wrap().gap_1();
            for (index, choice) in platform::Modifiers::ALL.into_iter().enumerate() {
                modifiers = modifiers.child(button(
                    ("settings-modifier", index),
                    lang.text(choice.label()),
                    choice == shortcut.modifiers,
                    true,
                    cx,
                    move |app| {
                        let mut next = platform::Shortcut {
                            modifiers: choice,
                            ..shortcut
                        };
                        if !next.choices().any(|candidate| candidate == next.key) {
                            next.key = platform::Key::Function(10);
                        }
                        app.set_shortcut(action, next);
                    },
                ));
            }
            let mut choices = row().flex_wrap().gap_1();
            for (index, key) in shortcut.choices().enumerate() {
                let next = platform::Shortcut { key, ..shortcut };
                choices = choices.child(
                    button(
                        ("settings-key", index),
                        key.to_string(),
                        key == shortcut.key,
                        next != other,
                        cx,
                        move |app| {
                            app.set_shortcut(action, next);
                            app.shortcut_editor = None;
                        },
                    )
                    .min_w(px(42.)),
                );
            }
            panel = panel.child(modifiers).child(choices);
        }
        panel.child(
            row()
                .flex_wrap()
                .child(button(
                    "settings-swap-keys",
                    lang.text("Swap keys"),
                    false,
                    editable,
                    cx,
                    Self::swap_shortcuts,
                ))
                .child(button(
                    "settings-default-keys",
                    lang.text("Default keys"),
                    false,
                    editable,
                    cx,
                    Self::default_shortcuts,
                )),
        )
    }

    fn capture_preferences(&mut self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        card(p)
            .child(heading(lang.text("Recording preferences"), p))
            .child(CaptureOption::Foreground.control(self, cx))
            .child(CaptureOption::Sounds.control(self, cx))
            .child(CaptureOption::ShowHud.control(self, cx))
            .child(CaptureOption::AttachSystem.control(self, cx))
    }

    fn set_global_hotkeys(&mut self, enabled: bool) {
        if enabled {
            if self.hotkeys.is_some() {
                return;
            }
            #[cfg(windows)]
            let registration = self.register_global_keys();
            match registration {
                Ok(keys) => self.hotkeys = Some(keys),
                Err(error) => self.fail(error),
            }
        } else {
            self.hotkeys = None;
            if !self.prefs.game_shortcut {
                self.overlay_key = None;
            }
            self.live.record_from_monitor = false;
        }
    }

    fn session_permissions(&mut self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let keys = self.prefs.shortcuts;
        let shortcuts = if self.opaque {
            lang.message(
                "{} toggles capture. The overlay is unavailable in opaque mode.",
                [keys.capture.to_string()],
            )
        } else {
            lang.message(
                "{} toggles capture. {} toggles the overlay.",
                [keys.capture.to_string(), keys.overlay.to_string()],
            )
        };
        let hotkeys = col()
            .gap_1()
            .child(toggle(
                "settings-hotkeys",
                lang.text("Global hotkeys"),
                self.hotkeys.is_some(),
                true,
                cx,
                Self::set_global_hotkeys,
            ))
            .child(label(shortcuts, 12., p.muted));
        let recovery = col().gap_1()
            .child(toggle("settings-recover", lang.text("Recover unsaved edits"), self.recover_edits, true, cx,
                |app, enabled| app.recover_edits = enabled))
            .child(label(
                lang.text("Try to save edited copies on unexpected exit. Files can include labels and comments."),
                12., p.muted,
            ));
        card(p)
            .child(heading(lang.text("Session controls"), p))
            .child(label(
                lang.text("These switches reset when RustCapX closes."),
                12.,
                p.muted,
            ))
            .child(hotkeys)
            .child(recovery)
            .child(CaptureOption::Sensors.control(self, cx))
            .child(CaptureOption::Hwinfo.control(self, cx))
            .child(self.rustburner_choice(cx))
            .child(CaptureOption::LogicalCpu.control(self, cx))
            .child(CaptureOption::Obs.control(self, cx))
    }

    fn local_preferences(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let path = self.profile.file.display().to_string();
        let copy = copy_path("copy-settings-path", path.clone(), lang, cx);
        let mut panel = card(p)
            .child(heading(lang.text("Local preferences"), p))
            .child(
                row()
                    .child(
                        label(&path, 13., p.muted)
                            .id("settings-path")
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .tooltip(library_tip(path, p)),
                    )
                    .child(copy),
            )
            .child(label(
                lang.text("Changes are saved automatically, separately from CapFrameX."),
                12.,
                p.muted,
            ));
        if self.profile.portable_dir.is_some() {
            panel = panel.child(label(lang.text("Portable mode keeps captures beside the program. Changes to folders and executables reset on exit."), 12., p.muted));
        }
        if self.profile.behind() {
            panel = panel.child(
                row()
                    .flex_wrap()
                    .child(label(
                        lang.text("Your last changes to the settings are not saved."),
                        13.,
                        p.gold,
                    ))
                    .child(button(
                        "settings-save",
                        lang.text("Save settings"),
                        true,
                        true,
                        cx,
                        |app| app.keep_settings(true),
                    )),
            );
        }
        let idle = !self.live.busy();
        if !self.shell.confirm_defaults {
            return panel.child(row().child(button(
                "settings-reset",
                lang.text("Restore defaults…"),
                false,
                idle,
                cx,
                |app| app.shell.confirm_defaults = true,
            )));
        }
        panel
            .child(label(
                lang.text("Reset all settings, shortcuts and the overlay layout? Recordings and game profiles stay."),
                13.,
                p.text,
            ))
            .child(
                row()
                    .flex_wrap()
                    .child(button(
                        "settings-reset-cancel",
                        lang.text("Cancel"),
                        false,
                        true,
                        cx,
                        |app| app.shell.confirm_defaults = false,
                    ))
                    .child(button(
                        "settings-reset-confirm",
                        lang.text("Restore defaults"),
                        true,
                        idle,
                        cx,
                        Self::restore_defaults,
                    )),
            )
    }

    fn restore_defaults(&mut self) {
        if self.live.busy() {
            return;
        }
        let lang = self.prefs.language;
        let mut defaults = self.profile.defaults();
        defaults.game_profiles = std::mem::take(&mut self.prefs.game_profiles);
        self.prefs = defaults;
        self.game_profiles = Default::default();
        self.shortcut_editor = None;
        self.hotkeys = None;
        self.overlay_key = None;
        self.live.sensors = false;
        self.live.hwinfo = false;
        self.live.rustburner = false;
        self.live.rustburner_gpu = 0;
        self.live.logical_cpu = false;
        self.live.obs_enabled = false;
        self.live.hud = false;
        self.live.gpu_feed = overlay::GpuFeed::Auto;
        self.live.monitor_only = false;
        self.live.monitor_duration_s = None;
        self.live.record_from_monitor = false;
        #[cfg(windows)]
        {
            self.live.follow_display = false;
        }
        self.recover_edits = false;
        self.machine = None;
        self.library.clear();
        self.shell.confirm_defaults = false;
        // Everything, because a game profile may have left another value in the file.
        if self.profile.in_use()
            && let Err(error) = self.profile.save(&self.prefs)
        {
            self.fail(error);
        } else {
            self.inform(lang.text("Defaults restored."));
        }
    }
}

/// Text in the window cannot be selected.
fn copy_path(
    id: impl Into<ElementId>,
    path: String,
    lang: Language,
    cx: &mut Context<Desktop>,
) -> Stateful<Div> {
    let p = colors(cx);
    let name = lang.text("Copy path");
    button_with_context(id, "\u{e8c8}", false, true, cx, move |app, cx| {
        cx.write_clipboard(
            ClipboardKind::Standard,
            ClipboardItem::new_string(path.clone()),
        );
        app.inform(lang.text("Path copied."));
    })
    .font_family("Segoe MDL2 Assets")
    .font_weight(FontWeight::NORMAL)
    .debug_selector(|| name.to_owned())
    .aria_label(name)
    .tooltip(library_tip(name, p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Page;
    use serde_json::json;

    /// What a start without `--portable` uses, in a folder of the test.
    fn standard(folder: &Path) -> Profile {
        Profile {
            file: folder.join("preferences.json"),
            ..Profile::default()
        }
    }

    fn content(profile: &Profile) -> Value {
        serde_json::from_slice(&std::fs::read(&profile.file).unwrap()).unwrap()
    }

    /// The desktop after a start with the settings in this folder.
    fn started(folder: &Path) -> Desktop {
        let mut app = Desktop::default();
        app.profile = standard(folder);
        app.prefs = app.profile.load().unwrap();
        app
    }

    #[test]
    fn closing_right_after_a_change_keeps_that_change_and_writes_no_other_setting() {
        type Change = fn(&mut Desktop);
        let changes: [(&str, Value, Change); 7] = [
            ("duration_s", json!(60), |app| app.prefs.duration_s = 60),
            ("source", json!("PresentMon"), |app| {
                app.prefs.source = Source::PresentMon
            }),
            ("target", json!(144.0), |app| app.prefs.target = 144.),
            ("timing", json!("display"), |app| {
                app.prefs.timing = Timing::Display
            }),
            ("capture_sounds", json!(true), |app| {
                CaptureOption::Sounds.set(app, true)
            }),
            ("layout", json!(1.25), |app| app.prefs.layout.scale = 1.25),
            ("shortcuts", json!(8), |app| {
                let key = platform::Key::Function(8);
                let old = app.prefs.shortcuts.capture;
                app.set_shortcut(platform::Action::Capture, platform::Shortcut { key, ..old });
            }),
        ];
        for (name, value, change) in changes {
            let dir = tempfile::tempdir().unwrap();
            let mut app = started(dir.path());
            change(&mut app);
            assert!(app.tick(true), "{name}");
            let saved = content(&app.profile);
            let names: Vec<_> = saved.as_object().unwrap().keys().collect();
            assert_eq!(names, [name]);
            let found = match name {
                "layout" => &saved[name]["scale"],
                "shortcuts" => &saved[name]["capture"]["function"],
                _ => &saved[name],
            };
            assert_eq!(found, &value, "{name}");
            assert_eq!(started(dir.path()).prefs, app.prefs);
        }
    }

    #[test]
    fn a_change_is_saved_once_it_rests() {
        let dir = tempfile::tempdir().unwrap();
        let profile = standard(dir.path());
        let mut prefs = profile.load().unwrap();
        let start = Instant::now();
        // Half the time passes between two steps of a slider.
        for step in 0..8 {
            prefs.target = 100. + f64::from(step);
            profile
                .keep(&prefs, start + REST / 2 * step, false)
                .unwrap();
            assert!(!profile.file.exists());
        }
        let end = start + REST / 2 * 7;
        profile.keep(&prefs, end + REST / 2, false).unwrap();
        assert!(!profile.file.exists());
        profile.keep(&prefs, end + REST, false).unwrap();
        assert_eq!(content(&profile), json!({"target": 107.0}));
        // Without another change nothing is written again, not even at the end.
        std::fs::remove_file(&profile.file).unwrap();
        profile.keep(&prefs, end + REST * 9, false).unwrap();
        profile.keep(&prefs, end + REST * 9, true).unwrap();
        assert!(!profile.file.exists());
    }

    #[test]
    fn what_belongs_to_the_session_is_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = started(dir.path());
        app.prefs.source = Source::Replay;
        app.live.sensors = true;
        app.live.hud = true;
        app.recover_edits = true;
        app.keep_settings(true);
        app.change_for_session(|prefs| {
            prefs.duration_s = 73;
            prefs.target = 60.;
        })
        .unwrap();
        // What the overlay editor does with a layout when it opens.
        app.prefs.layout = app.prefs.layout.normalized();
        app.keep_settings(true);
        assert!(!app.profile.file.exists());
        // Changed by hand, a value of the game profile is a choice like any other.
        app.prefs.duration_s = 74;
        app.keep_settings(true);
        assert_eq!(content(&app.profile), json!({"duration_s": 74}));

        let profile = Profile::portable(&dir.path().join("rustcapx.exe"));
        let mut prefs = profile.load().unwrap();
        prefs.recordings = dir.path().join("Elsewhere");
        prefs.presentmon = Some(dir.path().join("PresentMon.exe"));
        profile.keep(&prefs, Instant::now(), true).unwrap();
        assert!(!profile.file.exists());
        prefs.delay_s = 5;
        profile.keep(&prefs, Instant::now(), true).unwrap();
        assert_eq!(content(&profile), json!({"delay_s": 5}));
    }

    #[test]
    fn a_session_preset_cannot_replace_an_edit_that_failed_to_save() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = started(dir.path());
        std::fs::write(&app.profile.file, "broken").unwrap();
        app.prefs.duration_s = 60;
        assert!(
            app.change_for_session(|prefs| prefs.duration_s = 73)
                .is_err()
        );
        assert_eq!(app.prefs.duration_s, 60);
        assert!(app.profile.behind());
        std::fs::remove_file(&app.profile.file).unwrap();
        app.change_for_session(|prefs| prefs.duration_s = 73)
            .unwrap();
        assert_eq!(app.prefs.duration_s, 73);
        assert!(app.tick(true));
        assert_eq!(content(&app.profile), json!({"duration_s": 60}));
    }

    #[test]
    fn a_change_that_cannot_be_saved_is_reported_once_and_before_closing() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = started(dir.path());
        std::fs::write(&app.profile.file, "broken").unwrap();
        app.prefs.delay_s = 5;
        let now = Instant::now();
        let failures = (0..20)
            .filter(|&i| app.profile.keep(&app.prefs, now + REST * i, false).is_err())
            .count();
        assert_eq!(failures, 1);
        assert!(app.profile.behind());
        assert!(!app.tick(true) && app.confirm_close && !app.allow_close);
        assert!(app.notice.as_ref().unwrap().error);
        assert_eq!(
            std::fs::read_to_string(&app.profile.file).unwrap(),
            "broken"
        );
        // The user moves the file away and tries again.
        std::fs::remove_file(&app.profile.file).unwrap();
        app.keep_settings(true);
        assert!(!app.profile.behind());
        assert_eq!(content(&app.profile), json!({"delay_s": 5}));
        app.confirm_close = false;
        assert!(app.tick(true));
    }

    #[test]
    fn a_change_survives_another_program_that_holds_the_file_for_a_moment() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = started(dir.path());
        app.prefs.delay_s = 5;
        let now = Instant::now();
        app.profile.keep(&app.prefs, now, false).unwrap();
        let guard = storage::lock_preferences(&app.profile.file).unwrap();
        app.profile.keep(&app.prefs, now + REST, false).unwrap();
        drop(guard);
        app.profile.keep(&app.prefs, now + REST * 2, false).unwrap();
        assert_eq!(content(&app.profile), json!({"delay_s": 5}));
        assert!(!app.profile.behind());
    }

    #[test]
    fn rates_are_written_as_people_write_them() {
        for (rate, text) in [
            (60000. / 1001., "59.94"),
            (24000. / 1001., "23.976"),
            (119.88, "119.88"),
            (120., "120"),
            (1000., "1000"),
            (37.5, "37.5"),
        ] {
            assert_eq!(rate_text(rate), text);
        }
        for text in ["59.94", " 59,94 ", "60000/1001"] {
            assert!((read_rate(text).unwrap() - 59.94).abs() < 0.001, "{text}");
        }
        for text in ["", "0", "1001", "fast"] {
            assert!(read_rate(text).is_err(), "{text}");
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn restoring_the_defaults_asks_first_and_is_kept() {
        let mut test = gpui::TestAppContext::builder()
            .with_seed(0)
            .with_text_system(gpui_platform_windows::text_system().unwrap())
            .build();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_owned();
        let (app, mut view) = test.add_window_view(|_, _| {
            let mut app = started(&folder);
            app.select_page(Page::Settings);
            app
        });
        view.simulate_resize(gpui::size(px(1300.), px(2160.)));
        app.update(&mut test, |app, cx| {
            app.prefs.duration_s = 60;
            app.prefs.layout.scale = 1.5;
            app.keep_settings(true);
            // The value of a game profile, which happens to be the default.
            app.change_for_session(|prefs| prefs.duration_s = 20)
                .unwrap();
            cx.notify();
        });
        test.run_until_parked_with_frame();
        let mut click = |name: &'static str| {
            let at = view
                .debug_bounds(name)
                .unwrap_or_else(|| panic!("{name}"))
                .center();
            view.simulate_mouse_move(at, None, Default::default());
            view.simulate_click(at, Default::default());
            test.run_until_parked_with_frame();
        };
        click("Restore defaults…");
        click("Cancel");
        click("Restore defaults…");
        app.read_with(&test, |app, _| assert_eq!(app.prefs.layout.scale, 1.5));
        assert_eq!(content(&standard(dir.path()))["duration_s"], 60);
        click("Restore defaults");
        app.read_with(&test, |app, _| {
            assert_eq!(app.prefs, app.profile.defaults());
            assert!(!app.shell.confirm_defaults);
        });
        let reopened = started(dir.path());
        assert_eq!(reopened.prefs, reopened.profile.defaults());
        test.quit();
    }

    #[cfg(debug_assertions)]
    #[test]
    fn the_capture_page_says_what_it_forgets_and_keeps_the_rest() {
        let mut test = gpui::TestAppContext::builder()
            .with_seed(0)
            .with_text_system(gpui_platform_windows::text_system().unwrap())
            .build();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_owned();
        let (app, mut view) = test.add_window_view(|_, _| {
            let mut app = started(&folder);
            app.select_page(Page::Capture);
            app
        });
        view.simulate_resize(gpui::size(px(1300.), px(1400.)));
        test.run_until_parked_with_frame();
        for name in ["60s", "5s", "Read hardware sensors"] {
            let at = view.debug_bounds(name).unwrap().center();
            view.simulate_mouse_move(at, None, Default::default());
            view.simulate_click(at, Default::default());
            test.run_until_parked_with_frame();
        }
        let note = "These switches reset when RustCapX closes.";
        assert!(view.debug_bounds(note).is_some());
        app.update(&mut test, |app, _| {
            assert!(app.live.sensors);
            assert!(app.tick(true));
            assert_eq!(
                content(&app.profile),
                json!({"duration_s": 60, "delay_s": 5})
            );
        });
        test.quit();
    }

    #[cfg(windows)]
    #[test]
    fn update_consent_is_explicit_and_independent_of_pending_preferences() {
        use super::super::updates::Mode;
        let dir = tempfile::tempdir().unwrap();
        let profile = standard(dir.path());
        let old = json!({"duration_s": 77, "future": {"enabled": true}});
        std::fs::write(&profile.file, old.to_string()).unwrap();
        assert_eq!(profile.load().unwrap().updates, Mode::Off);
        for mode in [Mode::Notify, Mode::OnExit, Mode::Off] {
            profile.save_updates(mode).unwrap();
            assert_eq!(profile.load().unwrap().updates, mode);
            let mut fields = content(&profile);
            fields.as_object_mut().unwrap().remove("updates");
            assert_eq!(fields, old);
        }
        std::fs::write(&profile.file, b"broken").unwrap();
        assert!(profile.save_updates(Mode::OnExit).is_err());
        assert_eq!(std::fs::read(&profile.file).unwrap(), b"broken");
    }

    #[test]
    fn language_controls_change_navigation_and_save_only_the_language() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Desktop::default();
        app.profile.file = dir.path().join("preferences.json");
        std::fs::write(&app.profile.file, br#"{"duration_s":51,"extra":9}"#).unwrap();
        app.prefs = app.profile.load().unwrap();
        app.prefs.duration_s = 76;
        app.select_page(Page::Settings);
        for (lang, capture, new_capture) in [
            (Language::German, "Aufnahme", "Neue Aufnahme"),
            (Language::French, "Capture", "Nouvelle capture"),
            (Language::Spanish, "Captura", "Nueva captura"),
            (Language::English, "Capture", "New capture"),
        ] {
            app.choose_language(lang);
            let current = app.prefs.language;
            assert_eq!(current, lang);
            assert_eq!(current.text(Page::Capture.label()), capture);
            assert_eq!(current.text(Page::Capture.title()), new_capture);
            assert_eq!(app.profile.load().unwrap().language, lang);
            assert_eq!(
                content(&app.profile),
                json!({"duration_s":51,"extra":9,"language":lang})
            );
        }
    }

    #[test]
    fn an_appearance_change_saves_only_the_chosen_mode() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Desktop::default();
        app.profile.file = dir.path().join("preferences.json");
        app.remember_appearance = true;
        let mut saved = json!({"duration_s": 77, "future_control": {"enabled": true}});
        std::fs::write(&app.profile.file, saved.to_string()).unwrap();
        app.prefs = app.profile.load().unwrap();
        assert_eq!(app.prefs.appearance, Appearance::Dark);
        app.prefs.duration_s = 22;
        app.prefs.recordings = dir.path().join("only-for-now");
        app.prefs.layout = overlay::Layout::default();
        app.select_page(Page::Settings);
        for (mode, key) in [(Appearance::Light, "light"), (Appearance::Dark, "dark")] {
            app.choose_appearance(mode);
            assert_eq!(app.prefs.appearance, mode);
            assert_eq!(app.prefs.duration_s, 22);
            assert_eq!(app.prefs.layout, overlay::Layout::default());
            saved["appearance"] = json!(key);
            assert_eq!(content(&app.profile), saved);
            assert_eq!(standard(dir.path()).load().unwrap().appearance, mode);
        }
    }

    #[test]
    fn portable_appearance_follows_the_executable_and_protects_an_invalid_profile() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("rustcapx.exe");
        let profile = Profile::portable(&exe);
        assert_eq!(profile.load().unwrap().appearance, Appearance::Dark);
        profile.save_appearance(Appearance::Light).unwrap();
        assert_eq!(content(&profile), json!({"appearance": "light"}));
        let reopened = Profile::portable(&exe);
        assert_eq!(reopened.load().unwrap().appearance, Appearance::Light);
        reopened.save_layout(&overlay::Layout::default()).unwrap();
        assert_eq!(content(&profile)["appearance"], "light");
        let bad = b"{invalid";
        std::fs::write(&profile.file, bad).unwrap();
        assert!(profile.save_appearance(Appearance::Dark).is_err());
        assert_eq!(std::fs::read(&profile.file).unwrap(), bad);
    }

    #[test]
    fn rustcapx_upgrades_the_previous_preview_only_on_explicit_save() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("CapFrameX-Rust/preferences.json");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        let original = json!({
            "duration_s": 91, "custom_key": "kept",
            "recordings": dir.path().join("Captures")
        })
        .to_string();
        std::fs::write(&old, &original).unwrap();
        let profile = standard(&dir.path().join("RustCapX"));
        let prefs = profile.load().unwrap();
        assert_eq!(prefs.duration_s, 91);
        assert_eq!(prefs.recordings, dir.path().join("Captures"));
        assert!(!profile.file.exists());
        profile.save_layout(&prefs.layout).unwrap();
        assert_eq!(content(&profile)["duration_s"], 91);
        assert_eq!(content(&profile)["custom_key"], "kept");
        assert_eq!(std::fs::read_to_string(&old).unwrap(), original);
        std::fs::write(&profile.file, r#"{"duration_s":123}"#).unwrap();
        assert_eq!(profile.load().unwrap().duration_s, 123);
        std::fs::write(&profile.file, "broken").unwrap();
        assert!(profile.load().is_err());
        assert!(profile.save(&prefs).is_err());
        assert_eq!(std::fs::read_to_string(&profile.file).unwrap(), "broken");
    }

    #[test]
    fn rustcapx_prefers_the_latest_readable_standard_profile_and_preserves_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        let first = standard(&dir.path().join("CapFrameX-Rust"));
        let old = standard(&dir.path().join("RustCap"));
        let current = standard(&dir.path().join("RustCapX"));
        let original = json!({
            "recordings": dir.path().join("Custom library"),
            "duration_s": 45, "game_shortcut": true, "updates": "on_exit",
            "layout": {"scale": 1.5}, "future": {"enabled": true}
        });
        for profile in [&first, &old] {
            std::fs::create_dir_all(profile.file.parent().unwrap()).unwrap();
        }
        std::fs::write(&first.file, r#"{"duration_s":11}"#).unwrap();
        std::fs::write(&old.file, "invalid").unwrap();
        assert!(current.load().is_err());
        std::fs::write(&old.file, original.to_string()).unwrap();
        let loaded = current.load().unwrap();
        assert_eq!(loaded.duration_s, 45);
        assert!(loaded.game_shortcut);
        assert_eq!(json!(loaded.layout)["scale"], 1.5);
        assert_eq!(loaded.recordings, dir.path().join("Custom library"));
        #[cfg(windows)]
        assert_eq!(loaded.updates, super::super::updates::Mode::OnExit);
        assert!(!current.file.exists());
        current.save_appearance(Appearance::Light).unwrap();
        let mut expected = original.clone();
        expected["appearance"] = json!("light");
        assert_eq!(content(&current), expected);
        assert_eq!(content(&old), original);
        assert_eq!(current.load().unwrap().appearance, Appearance::Light);
    }

    #[test]
    fn rustcapx_keeps_portable_paths_local_across_two_upgrades() {
        let dir = tempfile::tempdir().unwrap();
        let profile = Profile::portable(&dir.path().join("rustcapx.exe"));
        let first = dir.path().join("CapFrameX-Data");
        let old = dir.path().join("RustCap-Data");
        for folder in [&first, &old] {
            std::fs::create_dir_all(folder.join("Recordings")).unwrap();
        }
        let original = json!({
            "recordings": dir.path().join("External"),
            "presentmon": dir.path().join("External.exe"),
            "duration_s": 47, "other": 19
        })
        .to_string();
        std::fs::write(first.join("preferences.json"), "{}").unwrap();
        let previous = old.join("preferences.json");
        std::fs::write(&previous, &original).unwrap();
        let prefs = profile.load().unwrap();
        assert_eq!(prefs.recordings, old.join("Recordings"));
        assert!(prefs.presentmon.is_none());
        assert_eq!(prefs.duration_s, 47);
        assert!(!profile.file.exists());
        profile.save_appearance(Appearance::Light).unwrap();
        assert_eq!(
            content(&profile),
            json!({"duration_s": 47, "appearance": "light", "other": 19})
        );
        assert_eq!(std::fs::read_to_string(previous).unwrap(), original);
        assert_eq!(profile.load().unwrap().recordings, old.join("Recordings"));
    }

    #[test]
    fn portable_upgrade_keeps_the_old_library_and_ignores_external_paths() {
        let dir = tempfile::tempdir().unwrap();
        let previous = dir.path().join("CapFrameX-Data");
        std::fs::create_dir_all(previous.join("Recordings")).unwrap();
        let original = json!({
            "duration_s": 47,
            "presentmon": dir.path().join("skip.exe"),
            "recordings": dir.path().join("Unexpected"),
        })
        .to_string();
        std::fs::write(previous.join("preferences.json"), &original).unwrap();
        let profile = Profile::portable(&dir.path().join("rustcapx.exe"));
        let prefs = profile.load().unwrap();
        assert_eq!(prefs.duration_s, 47);
        assert!(prefs.presentmon.is_none());
        assert_eq!(prefs.recordings, previous.join("Recordings"));
        assert!(!profile.file.exists());
        profile.save_layout(&prefs.layout).unwrap();
        assert_eq!(
            profile.file,
            dir.path().join("RustCapX-Data/preferences.json")
        );
        assert!(content(&profile).get("presentmon").is_none());
        assert!(content(&profile).get("recordings").is_none());
        assert_eq!(
            std::fs::read_to_string(previous.join("preferences.json")).unwrap(),
            original
        );
        std::fs::create_dir_all(dir.path().join("RustCapX-Data/Recordings")).unwrap();
        assert_eq!(
            profile.load().unwrap().recordings,
            dir.path().join("RustCapX-Data/Recordings")
        );
    }

    #[test]
    fn a_rustcapx_profile_created_after_loading_the_old_preview_is_protected() {
        let dir = tempfile::tempdir().unwrap();
        let portable = Profile::portable(&dir.path().join("rustcapx.exe"));
        let old = dir.path().join("RustCap-Data/preferences.json");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "{}").unwrap();
        let prefs = portable.load().unwrap();
        std::fs::create_dir_all(portable.file.parent().unwrap()).unwrap();
        std::fs::write(&portable.file, r#"{"duration_s":180}"#).unwrap();
        assert!(portable.save(&prefs).is_err());
        assert_eq!(content(&portable)["duration_s"], 180);
    }

    #[test]
    fn portable_profiles_follow_the_executable_and_never_restore_a_program_to_launch() {
        let dir = tempfile::tempdir().unwrap();
        let old = Profile::portable(&dir.path().join("first/rustcapx.exe"));
        let other = Profile::portable(&dir.path().join("second/rustcapx.exe"));
        let mut settings = old.load().unwrap();
        assert_eq!(
            settings.recordings,
            dir.path().join("first/RustCapX-Data/Recordings")
        );
        assert!(!old.file.exists());
        settings.recordings = dir.path().join("arbitrary");
        settings.presentmon = Some(dir.path().join("PresentMon.exe"));
        settings.duration_s = 180;
        old.save(&settings).unwrap();
        let json = std::fs::read_to_string(&old.file).unwrap();
        assert!(!json.contains("arbitrary") && !json.contains("PresentMon.exe"));
        std::fs::create_dir_all(other.file.parent().unwrap()).unwrap();
        std::fs::copy(&old.file, &other.file).unwrap();
        let moved = other.load().unwrap();
        assert_eq!(moved.duration_s, 180);
        assert_eq!(
            moved.recordings,
            dir.path().join("second/RustCapX-Data/Recordings")
        );
        assert!(moved.presentmon.is_none());
    }
    #[test]
    fn recording_choices_remain_opt_in_when_loading_old_profiles() {
        let prefs = Preferences::parse(br#"{"duration_s": 31, "hotkeys": true}"#).unwrap();
        assert_eq!(prefs.duration_s, 31);
        assert_eq!(prefs.shortcuts, platform::Shortcuts::default());
        assert!(
            !prefs.capture_sounds
                && !prefs.auto_target
                && !prefs.show_hud_recording
                && !prefs.attach_system
        );
    }

    #[cfg(windows)]
    #[test]
    fn game_shortcut_saves_only_its_explicit_choice_and_the_matching_keys() {
        let folder = tempfile::tempdir().unwrap();
        let profile = standard(folder.path());
        std::fs::write(
            &profile.file,
            br#"{"duration_s":88,"updates":"on_exit","other":45}"#,
        )
        .unwrap();
        let loaded = profile.load().unwrap();
        assert!(!loaded.game_shortcut);
        let keys = loaded.shortcuts;
        profile.save_game_shortcut(true, keys).unwrap();
        let reopened = profile.load().unwrap();
        assert!(reopened.game_shortcut);
        assert_eq!(reopened.shortcuts.overlay.to_string(), "Alt+O");
        assert_eq!(reopened.duration_s, 88);
        let saved = content(&profile);
        assert!(saved.get("hotkeys").is_none());
        assert_eq!(saved["updates"], "on_exit");
        assert_eq!(saved["other"], 45);
        profile.save_game_shortcut(false, keys).unwrap();
        assert!(!profile.load().unwrap().game_shortcut);
    }

    #[test]
    fn switching_between_functions_and_letters_replaces_the_previous_key() {
        let dir = tempfile::tempdir().unwrap();
        let profile = standard(dir.path());
        let mut prefs = profile.load().unwrap();
        profile.save(&prefs).unwrap();
        let mut json = content(&profile);
        json["shortcuts"]["overlay"]["future"] = json!(7);
        std::fs::write(&profile.file, serde_json::to_vec(&json).unwrap()).unwrap();
        for key in [platform::Key::Function(8), platform::Key::Letter('Q')] {
            prefs.shortcuts.overlay.key = key;
            profile.save(&prefs).unwrap();
            assert_eq!(profile.load().unwrap().shortcuts.overlay.key, key);
            let saved = content(&profile);
            let binding = &saved["shortcuts"]["overlay"];
            assert_eq!(binding["future"], 7);
            assert_ne!(
                binding.get("function").is_some(),
                binding.get("letter").is_some()
            );
        }
    }

    #[test]
    fn save_choices_but_never_hotkey_registration() {
        let dir = tempfile::tempdir().unwrap();
        for profile in [
            standard(dir.path()),
            Profile::portable(&dir.path().join("rustcapx.exe")),
        ] {
            let mut settings = profile.load().unwrap();
            settings.shortcuts.capture = platform::Shortcut {
                modifiers: platform::Modifiers::CtrlAlt,
                key: platform::Key::Function(14),
            };
            settings.capture_sounds = true;
            settings.auto_target = true;
            settings.show_hud_recording = true;
            settings.attach_system = true;
            profile.save(&settings).unwrap();
            let saved = content(&profile);
            assert!(saved.get("hotkeys").is_none());
            assert_eq!(saved["shortcuts"]["capture"]["modifiers"], "ctrl_alt");
            let loaded = profile.load().unwrap();
            assert_eq!(loaded.shortcuts, settings.shortcuts);
            assert!(
                loaded.capture_sounds
                    && loaded.auto_target
                    && loaded.show_hud_recording
                    && loaded.attach_system
            );
            settings.shortcuts.capture = settings.shortcuts.overlay;
            assert!(profile.save(&settings).is_err());
            assert_eq!(content(&profile), saved);
        }
    }

    #[test]
    fn config_round_trip_is_separate_from_legacy_profile() {
        let dir = tempfile::tempdir().unwrap();
        let profile = standard(dir.path());
        let mut settings = profile.load().unwrap();
        assert!(!profile.file.exists());
        settings.duration_s = 42;
        profile.save(&settings).unwrap();
        assert_eq!(profile.load().unwrap().duration_s, 42);
        settings.delay_s = 99;
        assert!(profile.save(&settings).is_err());
        assert_eq!(profile.load().unwrap().delay_s, 0);
        let text = std::fs::read_to_string(&profile.file).unwrap();
        for key in [
            "hotkeys",
            "obs_enabled",
            "hardware_enabled",
            "hud_enabled",
            "hwinfo",
        ] {
            assert!(!text.contains(key));
        }
    }

    #[test]
    fn saving_the_layout_changes_no_other_setting() {
        let dir = tempfile::tempdir().unwrap();
        let profile = standard(dir.path());
        let mut before = json!({
            "recordings": dir.path().join("Captures"),
            "presentmon": dir.path().join("PresentMon.exe"),
            "source": "PresentMon",
            "duration_s": 42,
            "added_later": { "list": [1, 2.5, null] },
            "layout": { "scale": 2.0, "added_later": "soft" },
        });
        std::fs::write(&profile.file, before.to_string()).unwrap();
        profile.load().unwrap();
        let layout = overlay::Layout::default();
        profile.save_layout(&layout).unwrap();
        assert_eq!(profile.load().unwrap().layout, layout);

        let mut after = content(&profile);
        assert_eq!(after["layout"]["added_later"], "soft");
        for settings in [&mut before, &mut after] {
            settings.as_object_mut().unwrap().remove("layout").unwrap();
        }
        assert_eq!(after, before);
    }

    #[test]
    fn a_layout_saved_first_brings_no_other_setting_along() {
        let dir = tempfile::tempdir().unwrap();
        let profile = standard(dir.path());
        profile.load().unwrap();
        profile.save_layout(&overlay::Layout::default()).unwrap();
        let saved = content(&profile);
        let names: Vec<_> = saved.as_object().unwrap().keys().collect();
        assert_eq!(names, ["layout"]);
    }

    #[test]
    fn a_full_save_keeps_what_a_newer_version_added_and_clears_what_was_unset() {
        let dir = tempfile::tempdir().unwrap();
        let profile = standard(dir.path());
        let stored = json!({
            "presentmon": dir.path().join("PresentMon.exe"),
            "added_later": { "accent": "mint" },
            "layout": { "graph": { "ceiling_ms": 20.0, "target_fps": 60.0, "added_later": true } },
        });
        std::fs::write(&profile.file, stored.to_string()).unwrap();
        let mut settings = profile.load().unwrap();
        settings.duration_s = 42;
        settings.presentmon = None;
        settings.layout = overlay::Layout::default();
        profile.save(&settings).unwrap();

        let saved = content(&profile);
        assert_eq!(saved["added_later"], stored["added_later"]);
        assert_eq!(saved["layout"]["graph"]["added_later"], json!(true));
        let settings = profile.load().unwrap();
        assert_eq!(settings.duration_s, 42);
        assert!(settings.presentmon.is_none());
        assert_eq!(settings.layout, overlay::Layout::default());
    }

    #[test]
    fn a_file_this_version_cannot_read_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Preferences {
            duration_s: 42,
            ..Default::default()
        };
        let too_long = "{}".to_owned() + &" ".repeat(MAX_BYTES);
        for damaged in [
            "",
            r#"{ "duration_s": 42"#,
            r#"{ "duration_s": 99999 }"#,
            r#"{ "source": "Vulkan" }"#,
            r#"{"shortcuts":{"capture":{"modifiers":"ctrl","function":12},"overlay":{"modifiers":"shift","function":1}}}"#,
            r#"{"shortcuts":{"capture":{"modifiers":"unknown","function":7},"overlay":{"modifiers":"shift","function":1}}}"#,
            r#"{ "layout": { "items": [{ "metric": "npu_load" }] } }"#,
            too_long.as_str(),
        ] {
            // One session has used the file before it changed, the other starts with it.
            let running = standard(dir.path());
            running.save(&settings).unwrap();
            std::fs::write(&running.file, damaged).unwrap();
            let started = standard(dir.path());
            assert!(started.load().is_err(), "{damaged:.40}");
            for profile in [&running, &started] {
                for result in [
                    profile.save(&settings),
                    profile.save_layout(&settings.layout),
                ] {
                    let error = format!("{:#}", result.unwrap_err());
                    let file = profile.file.display().to_string();
                    assert!(error.contains(&file), "{error}");
                }
                let kept = std::fs::read(&profile.file).unwrap();
                assert!(kept == damaged.as_bytes(), "{damaged:.40}");
            }
            // Once the file is out of the way, the same session can save, and more than once.
            std::fs::remove_file(&started.file).unwrap();
            started.save(&settings).unwrap();
            started.save_layout(&settings.layout).unwrap();
            assert_eq!(started.load().unwrap().duration_s, 42);
            std::fs::remove_file(&started.file).unwrap();
        }
    }

    #[test]
    fn defaults_never_replace_settings_that_the_session_has_not_read() {
        let dir = tempfile::tempdir().unwrap();
        // One session finds no file, the other one that it cannot read. Both run on defaults.
        let first = standard(dir.path());
        first.load().unwrap();
        let failed = standard(dir.path());
        std::fs::write(&failed.file, "{").unwrap();
        assert!(failed.load().is_err());

        // Another window has saved, or the file is repaired or no longer in use elsewhere.
        let good = br#"{ "duration_s": 42 }"#;
        std::fs::write(&failed.file, good).unwrap();
        for profile in [&first, &failed] {
            assert!(profile.save(&Preferences::default()).is_err());
            assert!(profile.save_layout(&overlay::Layout::default()).is_err());
            assert_eq!(std::fs::read(&profile.file).unwrap(), good);
        }

        // The next start reads it and may write it again.
        let settings = failed.load().unwrap();
        failed.save(&settings).unwrap();
        assert_eq!(failed.load().unwrap().duration_s, 42);
    }

    #[test]
    fn a_portable_save_drops_the_paths_of_another_computer() {
        let dir = tempfile::tempdir().unwrap();
        let profile = Profile::portable(&dir.path().join("rustcapx.exe"));
        std::fs::create_dir_all(profile.file.parent().unwrap()).unwrap();
        let stored = json!({
            "recordings": dir.path().join("Captures"),
            "presentmon": dir.path().join("PresentMon.exe"),
            "duration_s": 42,
        });
        std::fs::write(&profile.file, stored.to_string()).unwrap();
        profile.load().unwrap();
        profile.save_layout(&overlay::Layout::default()).unwrap();
        let saved = content(&profile);
        assert!(saved.get("recordings").is_none() && saved.get("presentmon").is_none());
        assert_eq!(saved["duration_s"], json!(42));
    }

    #[test]
    fn a_layout_that_could_not_be_read_again_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let profile = standard(dir.path());
        profile.load().unwrap();
        // Too much for an `f32`. JSON has no infinity, so it would come out as `null`.
        let layout: overlay::Layout = serde_json::from_value(json!({ "scale": 1e39 })).unwrap();
        assert!(profile.save_layout(&layout).is_err());
        assert!(!profile.file.exists());
    }

    #[gpui::test]
    fn building_settings_in_each_language_and_theme_is_inert(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let desktop = cx.new(|_| Desktop::default());
        desktop.update(cx, |app, cx| {
            app.profile = standard(dir.path());
            app.select_page(Page::Settings);
            for lang in Language::ALL {
                app.prefs.language = lang;
                for mode in [Appearance::Light, Appearance::Dark] {
                    app.set_appearance(mode);
                    begin_frame(Palette::new(mode), cx);
                    for editor in [
                        None,
                        Some(platform::Action::Capture),
                        Some(platform::Action::Overlay),
                    ] {
                        app.shortcut_editor = editor;
                        let _ = app.settings_page(cx);
                    }
                }
            }
            assert!(!app.profile.file.exists());
            assert!(app.hotkeys.is_none() && app.overlay_key.is_none());
            assert!(!app.live.busy() && !app.jobs.busy() && app.machine.is_none());
            assert!(!app.live.sensors && !app.live.hwinfo && !app.live.rustburner);
            assert_eq!(app.prefs.shortcuts, platform::Shortcuts::default());
        });
    }

    #[test]
    fn an_unreadable_profile_rejects_language_writes_but_allows_a_session_theme() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Desktop::default();
        app.profile.file = dir.path().join("preferences.json");
        app.remember_appearance = true;
        std::fs::write(&app.profile.file, b"broken").unwrap();
        app.choose_language(Language::German);
        assert_eq!(app.prefs.language, Language::English);
        app.choose_appearance(Appearance::Light);
        assert_eq!(app.prefs.appearance, Appearance::Light);
        assert_eq!(std::fs::read(&app.profile.file).unwrap(), b"broken");
    }

    #[test]
    fn shortcut_edits_validate_both_actions_and_respect_an_active_session() {
        use platform::{Action, Key, Modifiers, Shortcut};
        let mut app = Desktop::default();
        let old = app.prefs.shortcuts;
        app.set_shortcut(Action::Capture, old.overlay);
        app.set_shortcut(
            Action::Overlay,
            Shortcut {
                modifiers: Modifiers::Alt,
                key: Key::Function(4),
            },
        );
        assert_eq!(app.prefs.shortcuts, old);
        let custom = Shortcut {
            modifiers: Modifiers::CtrlAlt,
            key: Key::Letter('G'),
        };
        app.set_shortcut(Action::Capture, custom);
        assert_eq!(app.prefs.shortcuts.capture, custom);
        assert!(app.hotkeys.is_none() && app.overlay_key.is_none());
        app.prefs.game_shortcut = true;
        app.swap_shortcuts();
        app.default_shortcuts();
        assert_eq!(app.prefs.shortcuts.capture, custom);
        app.prefs.game_shortcut = false;
        app.prefs.source = Source::Replay;
        app.prefs.delay_s = 60;
        app.toggle_capture();
        assert!(app.live.busy());
        app.default_shortcuts();
        CaptureOption::AttachSystem.set(&mut app, true);
        CaptureOption::Sensors.set(&mut app, true);
        app.restore_defaults();
        assert_eq!(app.prefs.shortcuts.capture, custom);
        assert!(!app.prefs.attach_system && !app.live.sensors);
    }

    #[test]
    fn shortcut_editing_and_recording_preferences_never_register_or_start_a_capture() {
        let mut app = Desktop::default();
        app.select_page(Page::Settings);
        let keys = app.prefs.shortcuts;
        app.swap_shortcuts();
        assert_eq!(app.prefs.shortcuts.overlay, keys.capture);
        assert_eq!(app.prefs.shortcuts.capture, keys.overlay);
        app.default_shortcuts();
        assert_eq!(app.prefs.shortcuts, keys);
        for option in [
            CaptureOption::ShowHud,
            CaptureOption::Sounds,
            CaptureOption::Foreground,
            CaptureOption::AttachSystem,
        ] {
            option.set(&mut app, true);
        }
        assert!(
            app.prefs.capture_sounds
                && app.prefs.auto_target
                && app.prefs.show_hud_recording
                && app.prefs.attach_system
        );
        assert!(app.hotkeys.is_none() && !app.live.busy() && !app.live.hud && !app.live.sensors);
        app.live.record_from_monitor = true;
        #[cfg(windows)]
        {
            app.live.follow_display = true;
        }
        app.restore_defaults();
        assert!(
            !app.prefs.capture_sounds
                && !app.prefs.auto_target
                && !app.prefs.show_hud_recording
                && !app.prefs.attach_system
        );
        assert!(!app.live.record_from_monitor);
        #[cfg(windows)]
        assert!(!app.live.follow_display);
    }

    #[test]
    fn rustburner_reuses_the_selected_gpu_without_polling_it_twice() {
        let mut app = Desktop::default();
        app.select_page(Page::Settings);
        assert!(!app.live.rustburner);
        CaptureOption::Sensors.set(&mut app, true);
        CaptureOption::Hwinfo.set(&mut app, true);
        app.live.use_rustburner(true);
        assert!(app.live.rustburner && !app.live.sensors && !app.live.hwinfo);
        app.live.rustburner_gpu = 2;
        CaptureOption::Sensors.set(&mut app, true);
        assert!(!app.live.rustburner && app.live.sensors);
        app.live.use_rustburner(true);
        assert_eq!(app.live.rustburner_gpu, 2);
        assert!(!app.live.busy());
        app.restore_defaults();
        assert!(!app.live.rustburner);
        assert_eq!(app.live.rustburner_gpu, 0);
    }

    #[test]
    fn hwinfo_is_a_choice_of_its_own_until_the_defaults_are_restored() {
        let mut app = Desktop::default();
        app.select_page(Page::Settings);
        CaptureOption::LogicalCpu.set(&mut app, true);
        assert!(app.live.logical_cpu && !app.live.hwinfo && !app.live.sensors);
        CaptureOption::Hwinfo.set(&mut app, true);
        assert!(app.live.hwinfo && !app.live.sensors);
        CaptureOption::Sensors.set(&mut app, true);
        assert!(app.live.hwinfo && app.live.sensors);
        CaptureOption::Hwinfo.set(&mut app, false);
        assert!(!app.live.hwinfo && app.live.sensors);
        CaptureOption::Hwinfo.set(&mut app, true);
        assert!(app.live.hwinfo && app.live.sensors);

        app.restore_defaults();
        assert!(!app.live.hwinfo && !app.live.sensors && !app.live.logical_cpu);
    }
}
