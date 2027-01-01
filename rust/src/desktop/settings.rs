use super::Desktop;
use super::game_profiles::GameProfile;
use super::theme::*;
use crate::model::Timing;
use crate::{overlay, platform, storage};
use anyhow::{Context, Result, ensure};
use egui::{RichText, Ui};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

/// A settings file with more bytes is neither read nor written.
const MAX_BYTES: usize = 1_048_576;

/// The desktop uses an explicit choice independent of the OS and of HUD designs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Light,
    #[default]
    Dark,
}

impl Appearance {
    pub(super) fn apply(self, ctx: &egui::Context) {
        let (theme, title_bar) = match self {
            Self::Light => (egui::Theme::Light, egui::SystemTheme::Light),
            Self::Dark => (egui::Theme::Dark, egui::SystemTheme::Dark),
        };
        ctx.set_theme(theme);
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(title_bar));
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

/// Saving combination choices never registers global hotkeys. Sampling,
/// live feeds and overlay visibility also require a fresh opt-in at launch.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub appearance: Appearance,
    pub language: super::language::Language,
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
    // Bounded snapshot for an explicit first save after an upgrade. Never
    // write into an earlier release's settings file.
    inherited: RefCell<Option<Vec<u8>>>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            file: settings_file(),
            portable_dir: None,
            loaded: Cell::new(false),
            inherited: RefCell::default(),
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
        Ok(settings)
    }

    /// Saves global settings, the overlay layout included.
    pub fn save(&self, prefs: &Preferences) -> Result<()> {
        self.update(prefs)
    }

    /// Saves the overlay layout alone. Paths and capture settings that were only meant for this
    /// session stay out of the file.
    pub(super) fn save_layout(&self, layout: &overlay::Layout) -> Result<()> {
        self.update(&BTreeMap::from([("layout", layout)]))
    }

    // Switching modes must not persist a pending change to a path or HUD.
    fn save_appearance(&self, choice: Appearance) -> Result<()> {
        self.update(&BTreeMap::from([("appearance", choice)]))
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
        self.edit(|fields| {
            fields.insert("game_shortcut".into(), Value::Bool(enabled));
            if enabled {
                merge(
                    fields,
                    Map::from_iter([("shortcuts".into(), serde_json::to_value(keys)?)]),
                );
            }
            Ok(())
        })
    }
    /// Merge individual changes without discarding settings from newer versions.
    fn update(&self, settings: &impl Serialize) -> Result<()> {
        self.edit(|fields| {
            // Through text, because a direct `Value` turns the `f32` 0.84 into 0.8399999737739563.
            let settings = serde_json::to_vec(settings)?;
            merge(fields, serde_json::from_slice(&settings)?);
            Ok(())
        })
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
                "Could not save the settings. {} was left unchanged. Move it away and save again, \
                 or repair it and restart RustCapX",
                self.file.display()
            )
        })?;
        change(&mut fields)?;
        if self.portable_dir.is_some() {
            // Game names are labels. Never inherit a program or recording path.
            fields.remove("recordings");
            fields.remove("presentmon");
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
    ensure!((250..=5000).contains(&sensor_ms), "Invalid sensor interval");
    ensure!((1.0..=1000.).contains(&target), "Invalid FPS target");
    Ok(())
}

pub(super) fn choice(ui: &mut Ui, title: &str, desc: &str, check: &mut bool) -> bool {
    let pal = colors(ui);
    use egui::{
        Align, Align2, FontId, Layout, Rect, Sense, Stroke, StrokeKind, WidgetInfo, WidgetType,
        vec2,
    };
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 98.).max(128.);
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 3.;
            ui.label(RichText::new(title).strong().color(pal.text));
            small(ui, desc);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (hit, mut response) = ui.allocate_exact_size(vec2(79., 32.), Sense::click());
            if response.clicked() {
                *check = !*check;
                response.mark_changed();
            }
            response.widget_info(|| {
                WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *check, title)
            });
            let track = Rect::from_center_size(hit.right_center() - vec2(21., 0.), vec2(40., 22.));
            let color = if *check { pal.trace } else { pal.muted };
            let painter = ui.painter();
            painter.text(
                hit.left_center(),
                Align2::LEFT_CENTER,
                if *check { "On" } else { "Off" },
                FontId::proportional(13.),
                color,
            );
            painter.rect(
                track,
                11,
                if *check { pal.trace } else { pal.base },
                Stroke::new(
                    1.0_f32,
                    if response.hovered() || response.has_focus() {
                        pal.text
                    } else {
                        color
                    },
                ),
                StrokeKind::Inside,
            );
            painter.circle_filled(
                track.center() + vec2(if *check { 9. } else { -9. }, 0.),
                7.,
                if *check { pal.base } else { pal.text },
            );
            response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(title)
                .changed()
        })
        .inner
    })
    .inner
}

pub(super) fn path_row(ui: &mut Ui, label: &str, path: Option<&Path>, button: &str) -> bool {
    let pal = colors(ui);
    let mut pick = false;
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2((ui.available_width() - 126.).max(120.), 0.),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                ui.label(RichText::new(label).strong().color(pal.text));
                let path =
                    path.map_or_else(|| "Nothing selected".into(), |p| p.display().to_string());
                ui.add(
                    egui::Label::new(RichText::new(&path).color(pal.muted).size(13.)).truncate(),
                )
                .on_hover_text(path);
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            pick = ui.add(secondary(button)).clicked();
        });
    });
    pick
}

impl Desktop {
    pub(super) fn system_panel(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section(ui, lang.text("This computer"));
                let label = if self.machine.is_some() { lang.text("Refresh details") } else { lang.text("Read system details") };
                if ui.add_enabled(!self.jobs.busy() && !self.live.busy(), secondary(label)).clicked() {
                    self.jobs.push(super::records::Job::Machine);
                }
                if self.machine.is_some() && ui.small_button(lang.text("Clear")).clicked() {
                    self.machine = None;
                }
            });
            if let Some(m) = &self.machine {
                egui::Grid::new("local_machine").spacing([24., 9.]).show(ui, |ui| {
                    let mut row = |label: &str, value: &str| {
                        if !value.is_empty() {
                            small(ui, label);
                            ui.add(egui::Label::new(value).wrap());
                            ui.end_row();
                        }
                    };
                    row("CPU", &m.cpu);
                    if let Some(logical) = m.logical_cpus {
                        row(lang.text("Logical CPUs"), &logical.to_string());
                    }
                    for gpu in &m.gpus {
                        row(lang.text("Display adapter"), gpu);
                    }
                    if let Some(bytes) = m.memory_bytes {
                        row("RAM", &format!("{:.1} GiB", bytes as f64 / (1u64 << 30) as f64));
                    }
                    row(lang.text("Mainboard"), m.board.as_deref().unwrap_or_default());
                    row(lang.text("OS"), m.os.as_deref().unwrap_or_default());
                });
                for note in &m.notes {
                    small(ui, note);
                }
                small(ui, lang.text("Use Library → Edit to add selected hardware labels to a copy."));
            } else {
                small(ui, lang.text("Read a local hardware summary on demand. Recordings only include hardware labels you choose."));
            }
        });
    }

    pub(super) fn choose_folder(&mut self) {
        match self.picker(platform::select_folder) {
            Ok(Some(folder)) => {
                self.prefs.recordings = folder;
                self.library.clear();
                self.refresh_library();
                self.remind_save();
            }
            Ok(None) => (),
            Err(e) => self.fail(e),
        }
    }
    pub(super) fn choose_exe(&mut self) {
        match self.picker(platform::open_executable) {
            Ok(Some(path)) => {
                self.prefs.presentmon = Some(path);
                self.remind_save();
            }
            Ok(None) => (),
            Err(e) => self.fail(e),
        }
    }
    fn remind_save(&mut self) {
        self.inform(if self.profile.portable_dir.is_some() {
            "Portable mode uses changed paths for this session only."
        } else {
            "Using the new path for this session. Choose Settings → Save settings to remember it."
        });
    }
    pub(super) fn choose_appearance(&mut self, ui: &Ui, choice: Appearance) {
        if self.prefs.appearance == choice {
            return;
        }
        self.set_appearance(choice);
        // Finish this pass in one palette. A second pass paints every view together.
        ui.ctx().request_repaint();
        if self.remember_appearance
            && let Err(error) = self.profile.save_appearance(choice)
        {
            self.fail(
                error.context("The theme changed for this session. RustCapX could not save it."),
            );
        }
    }

    pub(super) fn settings_page(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section(ui, lang.text("Language"));
                ui.add_space(10.);
                for choice in super::language::Language::ALL {
                    if option(ui, choice.name(), choice == lang).clicked() && lang != choice {
                        match self.profile.update(&BTreeMap::from([("language", choice)])) {
                            Ok(()) => {
                                self.prefs.language = choice;
                                ui.ctx().request_repaint();
                            }
                            Err(error) => self.fail(error.context("Could not save the language.")),
                        }
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                section(ui, lang.text("Appearance"));
                ui.add_space(10.);
                for (mode, label) in [
                    (Appearance::Light, lang.text("Light")),
                    (Appearance::Dark, lang.text("Dark")),
                ] {
                    if option(ui, label, self.prefs.appearance == mode).clicked() {
                        self.choose_appearance(ui, mode);
                    }
                }
                ui.add_space(8.);
                small(ui, lang.text("HUD colors are set separately in Overlay."));
            });
        });
        #[cfg(windows)]
        self.update_settings(ui);
        self.game_profile_settings(ui);
        if ui.available_width() >= 980. {
            ui.columns(2, |columns| {
                self.storage_preferences(&mut columns[0]);
                self.shortcut_preferences(&mut columns[0]);
                self.local_preferences(&mut columns[0]);
                self.session_permissions(&mut columns[1]);
                self.capture_preferences(&mut columns[1]);
            });
        } else {
            self.storage_preferences(ui);
            self.shortcut_preferences(ui);
            self.local_preferences(ui);
            self.session_permissions(ui);
            self.capture_preferences(ui);
        }
        self.system_panel(ui);
        #[cfg(not(windows))]
        small(ui, concat!("RustCapX ", env!("CARGO_PKG_VERSION")));
    }

    fn storage_preferences(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(ui, lang.text("Storage and capture"));
            ui.add_space(5.);
            if path_row(
                ui,
                lang.text("Recordings"),
                Some(&self.prefs.recordings),
                lang.text("Choose folder"),
            ) {
                self.choose_folder();
            }
            ui.separator();
            if path_row(
                ui,
                lang.text("PresentMon console  ·  optional"),
                self.prefs.presentmon.as_deref(),
                lang.text("Choose file"),
            ) {
                self.choose_exe();
            }
            if self.prefs.presentmon.is_some()
                && ui
                    .add_enabled(
                        !self.live.busy(),
                        egui::Button::new(lang.text("Forget executable")).small(),
                    )
                    .clicked()
            {
                self.prefs.presentmon = None;
                self.prefs.source = Source::Native;
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label(lang.text("Frame budget"));
                ui.add(
                    egui::DragValue::new(&mut self.prefs.target)
                        .speed(0.5)
                        .range(1.0..=1000.0)
                        .suffix(" FPS"),
                );
                small(
                    ui,
                    format!(
                        "{:.3} ms · Analysis, Compare and Pacer",
                        1000. / self.prefs.target
                    ),
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(lang.text("Sensor interval"));
                ui.add(
                    egui::DragValue::new(&mut self.prefs.sensor_ms)
                        .speed(25.)
                        .range(250..=5000)
                        .suffix(" ms"),
                );
                small(ui, lang.text("Used on the next sensor capture."));
            });
        });
    }

    fn shortcut_preferences(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(ui, lang.text("Keyboard shortcuts"));
            #[cfg(windows)]
            if !self.opaque { self.game_key_control(ui); ui.separator(); }
            let active = self.hotkeys.is_some() || self.overlay_key.is_some() || self.prefs.game_shortcut;
            let busy = self.live.busy();
            small(ui, if active {
                lang.text("Turn off Game shortcut and Global hotkeys before editing.")
            } else if busy {
                lang.text("Finish the current session before editing the keys.")
            } else {
                lang.text("Save settings to remember these keys. Enable Global hotkeys each time you open RustCapX.")
            });
            ui.add_enabled_ui(!active && !busy, |ui| {
                let mut keys = self.prefs.shortcuts;
                shortcut_row(ui, lang.text("Capture"), &mut keys.capture);
                shortcut_row(ui, lang.text("Overlay"), &mut keys.overlay);
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button(lang.text("Swap keys")).clicked() {
                        std::mem::swap(&mut keys.capture, &mut keys.overlay);
                    }
                    if ui.small_button(lang.text("Default keys")).clicked() {
                        keys = platform::Shortcuts::default();
                    }
                });
                if keys != self.prefs.shortcuts {
                    match keys.validate() {
                        Ok(()) => self.prefs.shortcuts = keys,
                        Err(error) => self.fail(error),
                    }
                }
            });
        });
    }

    fn capture_preferences(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(ui, lang.text("Recording preferences"));
            small(ui, lang.text("Use Save settings to remember these choices."));
            ui.add_enabled_ui(!self.live.busy(), |ui| {
                choice(ui, lang.text("Target the foreground window"),
                    lang.text("The capture shortcut selects the focused app on start. The Start button still uses the selected PID."),
                    &mut self.prefs.auto_target);
                ui.separator();
                choice(ui, lang.text("Capture sounds"),
                    lang.text("Play cues for the first frames, completed saves and recording errors."),
                    &mut self.prefs.capture_sounds);
                ui.separator();
                choice(ui, lang.text("Show overlay during recordings"),
                    lang.text("Keep the external overlay visible when enabled. Leave off for baseline measurements."),
                    &mut self.prefs.show_hud_recording);
                ui.separator();
                choice(ui, lang.text("Attach system details"),
                    lang.text("Add CPU, GPU, memory, driver and Windows details to recordings when available. Review before sharing."),
                    &mut self.prefs.attach_system);
            });
        });
    }

    fn session_permissions(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(ui, lang.text("Session controls"));
            small(ui, lang.text("These switches reset when RustCapX closes."));
            ui.add_space(2.);
            let mut enabled = self.hotkeys.is_some();
            let keys = self.prefs.shortcuts;
            let shortcuts = if self.opaque {
                format!("{} toggles capture. The overlay is unavailable in opaque mode.", keys.capture)
            } else {
                format!("{} toggles capture. {} toggles the overlay.", keys.capture, keys.overlay)
            };
            if choice(ui, lang.text("Global hotkeys"), &shortcuts, &mut enabled) {
                if enabled {
                    let ctx = ui.ctx().clone();
                    #[cfg(windows)]
                    let registration = self.register_global_keys(ctx);
                    #[cfg(not(windows))]
                    let registration = platform::Hotkeys::register_with_wake(move || ctx.request_repaint());
                    match registration {
                        Ok(keys) => self.hotkeys = Some(keys),
                        Err(e) => self.fail(e),
                    }
                } else {
                    self.hotkeys = None;
                    if !self.prefs.game_shortcut { self.overlay_key=None; }
                    self.live.record_from_monitor = false;
                }
            }
            ui.separator();
            choice(
                ui, lang.text("Recover unsaved edits"),
                lang.text("Try to save edited copies on unexpected exit. Files can include labels and comments."),
                &mut self.recover_edits,
            );
            ui.separator();
            ui.add_enabled_ui(!self.live.busy(), |ui| {
                if choice(
                    ui,
                    lang.text("Read hardware sensors"),
                    lang.text("Sample CPU, memory and supported NVIDIA sensors during capture. No driver installation."),
                    &mut self.live.sensors,
                ) && self.live.sensors {
                    self.live.rustburner = false;
                }
                ui.separator();
                if choice(
                    ui,
                    lang.text("Read HWiNFO"),
                    lang.text("Use an existing shared sensor feed. Enable sharing in HWiNFO first."),
                    &mut self.live.hwinfo,
                ) && self.live.hwinfo {
                    self.live.rustburner = false;
                }
                ui.separator();
                self.live.rustburner_choice(ui, lang);
                ui.separator();
                choice(
                    ui,
                    lang.text("Logical CPU loads"),
                    lang.text("Read individual Windows processor counters for CPU tiles and heat maps."),
                    &mut self.live.logical_cpu,
                );
                ui.separator();
                choice(
                    ui,
                    lang.text("OBS text output"),
                    lang.text("Create a local text file for an OBS text source during recording. No network service."),
                    &mut self.live.obs_enabled,
                );
            });
        });
    }

    fn local_preferences(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(ui, lang.text("Local preferences"));
            let path = self.profile.file.display().to_string();
            ui.add(egui::Label::new(RichText::new(&path).size(13.).color(colors(ui).muted)).truncate())
                .on_hover_text(path);
            small(ui, lang.text("Saves RustCapX preferences separately from CapFrameX."));
            if self.profile.portable_dir.is_some() {
                small(ui, lang.text("Portable mode keeps captures beside the program. Changes to folders and executables reset on exit."));
            }
            ui.horizontal_wrapped(|ui| {
                if ui.add(action(ui, lang.text("Save settings"))).clicked() {
                    match self.profile.save(&self.prefs) {
                        Ok(()) => self.inform(lang.text("Preferences saved")),
                        Err(e) => self.fail(e),
                    }
                }
                if ui.add_enabled(!self.live.busy(), secondary(lang.text("Restore defaults"))).clicked() {
                    let mut defaults = self.profile.defaults();
                    defaults.game_profiles = std::mem::take(&mut self.prefs.game_profiles);
                    self.prefs = defaults;
                    self.game_profiles = Default::default();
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
                    self.inform(lang.text("Defaults restored for this session. Save settings to make them permanent."));
                }
            });
        });
    }
}

fn shortcut_row(ui: &mut Ui, title: &str, key: &mut platform::Shortcut) {
    ui.horizontal_wrapped(|ui| {
        ui.add_sized([76., 28.], egui::Label::new(title));
        egui::ComboBox::from_id_salt((title, "modifiers"))
            .selected_text(key.modifiers.label())
            .width(116.)
            .show_ui(ui, |ui| {
                for modifiers in platform::Modifiers::ALL {
                    ui.selectable_value(&mut key.modifiers, modifiers, modifiers.label());
                }
            });
        if !key.choices().any(|candidate| candidate == key.key) {
            key.key = platform::Key::Function(10);
        }
        if key.modifiers != platform::Modifiers::None {
            ui.label("+");
        }
        egui::ComboBox::from_id_salt((title, "function"))
            .selected_text(key.key.to_string())
            .width(76.)
            .show_ui(ui, |ui| {
                for candidate in key.choices() {
                    ui.selectable_value(&mut key.key, candidate, candidate.to_string());
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Page;
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, vec2};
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
        use crate::desktop::language::Language;
        let dir = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = Desktop {
            profile: standard(dir.path()),
            ..Default::default()
        };
        std::fs::write(&app.profile.file, br#"{"duration_s":51,"extra":9}"#).unwrap();
        app.prefs = app.profile.load().unwrap();
        app.prefs.duration_s = 76;
        app.select_page(Page::Settings);
        pass(&ctx, &mut app, vec![]);
        for lang in [
            Language::German,
            Language::French,
            Language::Spanish,
            Language::English,
        ] {
            click(&ctx, &mut app, lang.name(), &[lang.name()]);
            let labels = pass(&ctx, &mut app, vec![]);
            assert_eq!(app.prefs.language, lang);
            assert_eq!(app.profile.load().unwrap().language, lang);
            for key in ["Language", "Appearance", "Capture", "New capture"] {
                assert!(
                    labels.iter().any(|(text, _)| text == lang.text(key)),
                    "{lang:?}: {key}"
                );
            }
            assert_eq!(
                content(&app.profile),
                json!({"duration_s":51,"extra":9,"language":lang})
            );
        }
    }

    #[test]
    fn an_appearance_change_saves_only_the_chosen_mode() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = Desktop {
            profile: standard(dir.path()),
            remember_appearance: true,
            ..Default::default()
        };
        let mut saved = json!({"duration_s": 77, "future_control": {"enabled": true}});
        std::fs::write(&app.profile.file, saved.to_string()).unwrap();
        app.prefs = app.profile.load().unwrap();
        assert_eq!(app.prefs.appearance, Appearance::Dark);
        app.prefs.duration_s = 22;
        app.prefs.recordings = dir.path().join("only-for-now");
        app.prefs.layout = overlay::Layout::default();
        app.select_page(Page::Settings);
        pass(&ctx, &mut app, vec![]);
        pass(&ctx, &mut app, vec![]);
        for (label, mode, key) in [
            ("Light", Appearance::Light, "light"),
            ("Dark", Appearance::Dark, "dark"),
        ] {
            click(&ctx, &mut app, label, &[label]);
            pass(&ctx, &mut app, vec![]);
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

    /// One pass of a window with room for the whole page. Returns every text and its place.
    fn pass(ctx: &egui::Context, app: &mut Desktop, events: Vec<Event>) -> Vec<(String, Pos2)> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1300., 2400.))),
            events,
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| app.draw(ctx));
        let texts = output.shapes.iter().filter_map(|clipped| {
            let Shape::Text(text) = &clipped.shape else {
                return None;
            };
            let place = clipped.shape.visual_bounding_rect().center();
            Some((text.galley.text().to_owned(), place))
        });
        texts.collect()
    }

    /// Click the title itself or its switch on the right. The other settings
    /// column can have a different switch at almost exactly the same height.
    fn click(ctx: &egui::Context, app: &mut Desktop, title: &str, labels: &[&str]) {
        let texts = pass(ctx, app, vec![]);
        let title = texts.iter().find(|(text, _)| text == title);
        let anchor = title.expect("the title is on the page").1;
        let pos = texts
            .iter()
            .filter(|(text, place)| place.x >= anchor.x && labels.contains(&text.as_str()))
            .map(|(_, place)| *place)
            .min_by(|a, b| (a.y - anchor.y).abs().total_cmp(&(b.y - anchor.y).abs()))
            .expect("the label is on the page");
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        pass(ctx, app, vec![Event::PointerMoved(pos), button(true)]);
        pass(ctx, app, vec![button(false)]);
    }

    #[test]
    fn shortcut_editing_and_recording_preferences_never_register_or_start_a_capture() {
        let ctx = egui::Context::default();
        let mut app = Desktop::default();
        app.select_page(Page::Settings);
        let keys = app.prefs.shortcuts;
        click(&ctx, &mut app, "Swap keys", &["Swap keys"]);
        assert_eq!(app.prefs.shortcuts.overlay, keys.capture);
        assert_eq!(app.prefs.shortcuts.capture, keys.overlay);
        click(&ctx, &mut app, "Default keys", &["Default keys"]);
        assert_eq!(app.prefs.shortcuts, keys);
        for label in [
            "Show overlay during recordings",
            "Capture sounds",
            "Target the foreground window",
            "Attach system details",
        ] {
            click(&ctx, &mut app, label, &["On", "Off"]);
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
        click(&ctx, &mut app, "Restore defaults", &["Restore defaults"]);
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
        let ctx = egui::Context::default();
        let mut app = Desktop::default();
        app.select_page(Page::Settings);
        let switch = ["On", "Off"];
        assert!(!app.live.rustburner);
        click(&ctx, &mut app, "Read hardware sensors", &switch);
        click(&ctx, &mut app, "Read HWiNFO", &switch);
        click(&ctx, &mut app, "Read RustBurner", &switch);
        assert!(app.live.rustburner && !app.live.sensors && !app.live.hwinfo);
        app.live.rustburner_gpu = 2;
        click(&ctx, &mut app, "Read hardware sensors", &switch);
        assert!(!app.live.rustburner && app.live.sensors);
        click(&ctx, &mut app, "Read RustBurner", &switch);
        assert_eq!(app.live.rustburner_gpu, 2);
        assert!(!app.live.busy());
        click(&ctx, &mut app, "Restore defaults", &["Restore defaults"]);
        assert!(!app.live.rustburner);
        assert_eq!(app.live.rustburner_gpu, 0);
    }

    #[test]
    fn hwinfo_is_a_choice_of_its_own_until_the_defaults_are_restored() {
        let ctx = egui::Context::default();
        let mut app = Desktop::default();
        app.select_page(Page::Settings);
        let switch = ["On", "Off"];
        click(&ctx, &mut app, "Logical CPU loads", &switch);
        assert!(app.live.logical_cpu && !app.live.hwinfo && !app.live.sensors);
        click(&ctx, &mut app, "Read HWiNFO", &switch);
        assert!(app.live.hwinfo && !app.live.sensors);
        click(&ctx, &mut app, "Read hardware sensors", &switch);
        assert!(app.live.hwinfo && app.live.sensors);
        click(&ctx, &mut app, "Read HWiNFO", &switch);
        assert!(!app.live.hwinfo && app.live.sensors);
        click(&ctx, &mut app, "Read HWiNFO", &switch);
        assert!(app.live.hwinfo && app.live.sensors);

        let restore = "Restore defaults";
        click(&ctx, &mut app, restore, &[restore]);
        assert!(!app.live.hwinfo && !app.live.sensors && !app.live.logical_cpu);
    }
}
