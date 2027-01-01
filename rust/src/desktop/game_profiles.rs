//! A game name groups presets. It is never a path, process selector or launch request.
use super::{
    Desktop,
    settings::{Preferences, Profile, Source, validate_capture},
    theme::*,
};
use crate::{model::Timing, overlay};
use anyhow::{Context, Result, ensure};
use egui::{ComboBox, Ui};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

const MAX_NAME: usize = 64;
const MAX_EXE: usize = 255;

/// Keep this an allowlist. In particular, paths, foreground targeting, hardware
/// disclosure, integrations and permission to show the HUD stay outside it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GameProfile {
    executable: String,
    name: String,
    source: Source,
    duration_s: u64,
    delay_s: u64,
    sensor_ms: u64,
    pc_latency: bool,
    capture_sounds: bool,
    show_hud_recording: bool,
    timing: Timing,
    target: f64,
    layout: overlay::Layout,
}

fn valid_label(text: &str, max: usize) -> bool {
    !text.is_empty()
        && text.trim() == text
        && text.chars().count() <= max
        && !text.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn executable_name(text: &str) -> bool {
    valid_label(text, MAX_EXE)
        && !text.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && text.rsplit_once('.').is_some_and(|(stem, ext)| {
            ext.eq_ignore_ascii_case("exe")
                && !stem.is_empty()
                && !stem.ends_with([' ', '.'])
                && !stem.to_ascii_lowercase().contains(".exe ")
        })
}

// Some imported runs put a full Windows path in the application column.
fn recording_executable(application: &str) -> Option<&str> {
    application
        .rsplit(['\\', '/'])
        .next()
        .filter(|name| executable_name(name))
}

impl GameProfile {
    fn capture(executable: &str, name: &str, p: &Preferences) -> Result<Self> {
        let mut layout = p.layout.clone();
        // A saved preset can travel to another computer in portable mode.
        layout.keep_monitor(&overlay::Layout::default());
        let preset = Self {
            executable: executable.trim().into(),
            name: name.trim().into(),
            source: p.source,
            duration_s: p.duration_s,
            delay_s: p.delay_s,
            sensor_ms: p.sensor_ms,
            pc_latency: p.pc_latency,
            capture_sounds: p.capture_sounds,
            show_hud_recording: p.show_hud_recording,
            timing: p.timing,
            target: p.target,
            layout,
        };
        preset.validate()?;
        Ok(preset)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            executable_name(&self.executable),
            "Enter a game filename such as Game.exe without a path or arguments."
        );
        ensure!(
            valid_label(&self.name, MAX_NAME),
            "Enter a profile name of 1 to {MAX_NAME} characters."
        );
        validate_capture(self.duration_s, self.delay_s, self.sensor_ms, self.target)
    }

    pub(super) fn validate_all(profiles: &[Self]) -> Result<()> {
        let mut keys = BTreeSet::new();
        for preset in profiles {
            preset.validate()?;
            ensure!(
                keys.insert((preset.executable.to_lowercase(), preset.name.to_lowercase())),
                "Duplicate game profile"
            );
        }
        Ok(())
    }

    fn apply(&self, p: &mut Preferences) {
        p.source = self.source;
        p.duration_s = self.duration_s;
        p.delay_s = self.delay_s;
        p.sensor_ms = self.sensor_ms;
        p.pc_latency = self.pc_latency;
        p.capture_sounds = self.capture_sounds;
        p.show_hud_recording = self.show_hud_recording;
        p.timing = self.timing;
        p.target = self.target;
        let mut layout = self.layout.clone();
        layout.keep_monitor(&p.layout);
        p.layout = layout;
    }

    fn label(&self) -> String {
        format!("{}  ·  {}", self.executable, self.name)
    }

    fn summary(&self) -> String {
        format!(
            "{}  ·  {} s capture  ·  {} s delay  ·  {} ms sensors  ·  {} FPS",
            self.source.name(),
            self.duration_s,
            self.delay_s,
            self.sensor_ms,
            self.target
        )
    }
}

/// Freeze the replacement at the time the user asks to review it.
struct Change {
    index: usize,
    replacement: Option<GameProfile>,
}

impl Change {
    fn commit(self, profile: &Profile, games: &mut Vec<GameProfile>) -> Result<()> {
        let range = self.index..(self.index + 1).min(games.len());
        profile.edit(|fields| {
            let entries = fields
                .entry("game_profiles")
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .context("Invalid game profiles")?;
            // A confirmation must still refer to the same saved preset. Preserve
            // other records verbatim, including any unfamiliar layout options.
            let saved = entries
                .iter()
                .map(GameProfile::deserialize)
                .collect::<Result<Vec<_>, _>>()?;
            ensure!(
                saved == *games,
                "Game profiles changed on disk. Restart before editing them."
            );
            let value = self
                .replacement
                .as_ref()
                .map(|game| serde_json::from_slice::<Value>(&serde_json::to_vec(game)?))
                .transpose()?;
            entries.splice(range.clone(), value);
            Ok(())
        })?;
        games.splice(range, self.replacement);
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Editor {
    executable: String,
    name: String,
    pending: Option<Change>,
}

enum Action {
    Save,
    Apply,
    Delete,
    Confirm,
    Cancel,
}

impl Editor {
    fn selected(&self, games: &[GameProfile]) -> Option<usize> {
        let exe = self.executable.trim().to_lowercase();
        let name = self.name.trim().to_lowercase();
        games
            .iter()
            .position(|p| p.executable.to_lowercase() == exe && p.name.to_lowercase() == name)
    }

    fn choose_game(&mut self, exe: &str, games: &[GameProfile]) {
        self.executable = exe.to_owned();
        // Offer a matching preset without applying it or changing the capture PID.
        let key = exe.to_lowercase();
        if self.selected(games).is_none()
            && let Some(game) = games.iter().find(|p| p.executable.to_lowercase() == key)
        {
            self.name.clone_from(&game.name);
        }
    }

    fn draw(
        &mut self,
        ui: &mut Ui,
        lang: super::language::Language,
        games: &[GameProfile],
        recording: Option<&str>,
        busy: bool,
    ) -> Option<Action> {
        let mut request = None;
        if let Some(change) = &self.pending {
            let game = &games[change.index];
            let (verb, confirm) = if change.replacement.is_some() {
                (lang.text("Replace"), lang.text("Confirm replacement"))
            } else {
                (lang.text("Delete"), lang.text("Confirm deletion"))
            };
            ui.label(format!("{verb} “{}”?", game.label()));
            small(ui, format!("Saved  ·  {}", game.summary()));
            if let Some(new) = &change.replacement {
                small(ui, format!("New  ·  {}", new.summary()));
            }
            ui.horizontal_wrapped(|ui| {
                if ui.add(secondary(lang.text("Cancel"))).clicked() {
                    request = Some(Action::Cancel);
                } else if ui.add(action(ui, confirm)).clicked() {
                    request = Some(Action::Confirm);
                }
            });
            return request;
        }
        small(
            ui,
            lang.text("Save capture settings, the editable overlay layout and the Pacer target. Applying a profile affects only this session. Choose the process separately in Capture."),
        );
        ui.horizontal_wrapped(|ui| {
            if !games.is_empty() {
                let selected = self.selected(games);
                ComboBox::from_id_salt("saved-game-profiles")
                    .width(230.)
                    .truncate()
                    .selected_text(
                        selected.map_or_else(
                            || lang.text("Saved profiles").into(),
                            |i| games[i].label(),
                        ),
                    )
                    .show_ui(ui, |ui| {
                        for (i, game) in games.iter().enumerate() {
                            if ui
                                .selectable_label(selected == Some(i), game.label())
                                .clicked()
                            {
                                self.executable.clone_from(&game.executable);
                                self.name.clone_from(&game.name);
                            }
                        }
                    });
            }
            ui.add(
                field(&mut self.executable)
                    .desired_width(180.)
                    .hint_text("Game.exe")
                    .char_limit(MAX_EXE),
            );
            if let Some(exe) = recording
                && ui
                    .small_button(lang.text("From recording"))
                    .on_hover_text(format!("Use {exe} from the selected run."))
                    .clicked()
            {
                self.choose_game(exe, games);
            }
            ui.add(
                field(&mut self.name)
                    .desired_width(160.)
                    .hint_text(lang.text("Profile name"))
                    .char_limit(MAX_NAME),
            );
            let selected = self.selected(games);
            if let Some(i) = selected {
                if ui
                    .add_enabled(!busy, action(ui, lang.text("Apply profile")))
                    .on_disabled_hover_text(lang.text("Finish the current session first."))
                    .clicked()
                {
                    request = Some(Action::Apply);
                }
                if ui.add(secondary(lang.text("Replace…"))).clicked() {
                    request = Some(Action::Save);
                }
                if ui.add(secondary(lang.text("Delete…"))).clicked() {
                    request = Some(Action::Delete);
                }
                small(ui, games[i].summary());
            } else if ui.add(action(ui, lang.text("Save profile"))).clicked() {
                request = Some(Action::Save);
            }
        });
        request
    }
}

impl Desktop {
    pub(super) fn game_profile_settings(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(ui, lang.text("Game profiles"));
            let record = self.selected();
            let recording = record
                .data
                .runs
                .get(self.current.run)
                .filter(|r| !record.example && !r.is_synthetic())
                .and_then(|r| recording_executable(&r.id.application))
                .map(str::to_owned);
            if let Some(request) = self.game_profiles.draw(
                ui,
                lang,
                &self.prefs.game_profiles,
                recording.as_deref(),
                self.live.busy(),
            ) && let Err(error) = self.game_profile_action(request)
            {
                self.fail(error);
            }
        });
    }

    fn game_profile_action(&mut self, request: Action) -> Result<()> {
        let editor = &mut self.game_profiles;
        let games = &self.prefs.game_profiles;
        let selected = editor.selected(games);
        let change = match request {
            Action::Apply => {
                ensure!(!self.live.busy(), "Finish the current session first.");
                let preset = games[selected.context("Select a game profile")?].clone();
                preset.apply(&mut self.prefs);
                self.inform(format!(
                    "Applied {} for this session. Check the target in Capture.",
                    preset.label()
                ));
                return Ok(());
            }
            Action::Cancel => {
                editor.pending = None;
                return Ok(());
            }
            Action::Confirm => editor.pending.take().context("No pending profile change")?,
            Action::Delete => {
                editor.pending = Some(Change {
                    index: selected.context("Select a game profile")?,
                    replacement: None,
                });
                return Ok(());
            }
            Action::Save => {
                let preset = GameProfile::capture(&editor.executable, &editor.name, &self.prefs)?;
                let change = Change {
                    index: selected.unwrap_or(games.len()),
                    replacement: Some(preset),
                };
                if selected.is_some() {
                    editor.pending = Some(change);
                    return Ok(());
                }
                change
            }
        };
        let delete = change.replacement.is_none();
        change.commit(&self.profile, &mut self.prefs.game_profiles)?;
        if delete {
            editor.name.clear();
            self.inform("Game profile deleted.");
        } else {
            self.inform("Game profile saved.");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn desktop(dir: &tempfile::TempDir) -> Desktop {
        let profile = Profile::portable(&dir.path().join("rustcapx.exe"));
        Desktop {
            prefs: profile.load().unwrap(),
            profile,
            game_profiles: Editor {
                executable: "Game.exe".into(),
                name: "Benchmark".into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn choosing_a_recording_suggests_a_matching_profile_using_only_the_filename() {
        let mut editor = Editor::default();
        let prefs = Preferences::default();
        let games = [
            GameProfile::capture("Other.exe", "Play", &prefs).unwrap(),
            GameProfile::capture("GAME.exe", "Test", &prefs).unwrap(),
        ];
        let name = recording_executable(r"C:\Private\Game.exe").unwrap();
        editor.choose_game(name, &games);
        assert_eq!(editor.executable, "Game.exe");
        assert_eq!(editor.name, "Test");
        assert_eq!(editor.selected(&games), Some(1));
        assert!(recording_executable("Process 472").is_none());
        assert!(recording_executable("game.exe --extra").is_none());
    }

    #[test]
    fn profile_round_trip_restores_only_the_named_settings_on_explicit_apply() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = desktop(&dir);
        app.prefs.source = Source::PresentMon;
        app.prefs.presentmon = Some(dir.path().join("PresentMon.exe"));
        app.prefs.duration_s = 73;
        app.prefs.delay_s = 4;
        app.prefs.sensor_ms = 750;
        app.prefs.pc_latency = true;
        app.prefs.capture_sounds = true;
        app.prefs.show_hud_recording = true;
        app.prefs.auto_target = true;
        app.prefs.attach_system = true;
        app.prefs.timing = Timing::Display;
        app.prefs.target = 119.88;
        app.prefs.layout = overlay::Layout::default();
        app.live.hud = true;
        app.live.sensors = true;
        app.live.hwinfo = true;
        app.live.obs_enabled = true;
        app.game_profile_action(Action::Save).unwrap();
        let saved = fs::read(&app.profile.file).unwrap();
        let fields: Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(fields.as_object().unwrap().len(), 1);
        let preset = &fields["game_profiles"][0];
        for key in [
            "recordings",
            "presentmon",
            "hotkeys",
            "shortcuts",
            "hud",
            "sensors",
            "hwinfo",
            "obs_enabled",
            "auto_target",
            "attach_system",
            "pid",
            "launch",
        ] {
            assert!(preset.get(key).is_none(), "{key}");
        }
        assert!(!String::from_utf8_lossy(&saved).contains("PresentMon.exe"));
        let mut reopened = desktop(&dir);
        assert_eq!(reopened.prefs.duration_s, 20);
        assert_eq!(reopened.prefs.source, Source::Native);
        reopened.game_profile_action(Action::Apply).unwrap();
        assert_eq!(reopened.prefs.source, Source::PresentMon);
        assert_eq!(reopened.prefs.duration_s, 73);
        assert_eq!(reopened.prefs.delay_s, 4);
        assert_eq!(reopened.prefs.sensor_ms, 750);
        assert_eq!(reopened.prefs.target, 119.88);
        assert_eq!(reopened.prefs.timing, Timing::Display);
        assert_eq!(reopened.prefs.layout, app.prefs.layout);
        assert!(
            reopened.prefs.pc_latency
                && reopened.prefs.capture_sounds
                && reopened.prefs.show_hud_recording
        );
        assert!(reopened.prefs.presentmon.is_none() && reopened.hotkeys.is_none());
        assert!(
            !reopened.live.busy()
                && !reopened.live.hud
                && !reopened.live.sensors
                && !reopened.live.hwinfo
                && !reopened.live.obs_enabled
                && !reopened.prefs.auto_target
                && !reopened.prefs.attach_system
        );
        assert_eq!(fs::read(&app.profile.file).unwrap(), saved);
    }

    #[test]
    fn names_are_scoped_to_executables_and_destructive_edits_require_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = desktop(&dir);
        for (exe, name, target) in [
            ("Game.exe", "Benchmark", 60.),
            ("Game.exe", "Play", 120.),
            ("Other.exe", "Benchmark", 144.),
        ] {
            app.game_profiles.executable = exe.into();
            app.game_profiles.name = name.into();
            app.prefs.target = target;
            app.game_profile_action(Action::Save).unwrap();
        }
        app.game_profiles.executable = " game.EXE ".into();
        app.game_profiles.name = "benchmark".into();
        app.game_profile_action(Action::Apply).unwrap();
        assert_eq!(app.prefs.target, 60.);
        let before = fs::read(&app.profile.file).unwrap();
        app.prefs.target = 90.;
        for action in [Action::Save, Action::Delete] {
            app.game_profile_action(action).unwrap();
            assert!(app.game_profiles.pending.is_some());
            app.game_profile_action(Action::Cancel).unwrap();
            assert!(app.game_profile_action(Action::Confirm).is_err());
            assert_eq!(fs::read(&app.profile.file).unwrap(), before);
            assert_eq!(app.prefs.game_profiles.len(), 3);
        }
        app.game_profile_action(Action::Save).unwrap();
        app.prefs.target = 100.;
        app.game_profile_action(Action::Confirm).unwrap();
        let saved = desktop(&dir).prefs.game_profiles;
        assert_eq!(saved.len(), 3);
        assert_eq!(saved[0].target, 90.);
        app.game_profile_action(Action::Delete).unwrap();
        app.game_profile_action(Action::Confirm).unwrap();
        app.profile.save(&app.prefs).unwrap();
        assert_eq!(desktop(&dir).prefs.game_profiles, saved[1..]);
    }

    #[test]
    fn concurrent_edits_cannot_overwrite_an_unreviewed_change() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = desktop(&dir);
        first.game_profile_action(Action::Save).unwrap();
        first.game_profile_action(Action::Delete).unwrap();
        let mut second = desktop(&dir);
        second.prefs.duration_s = 25;
        second.game_profile_action(Action::Save).unwrap();
        second.game_profile_action(Action::Confirm).unwrap();
        let before = fs::read(&first.profile.file).unwrap();
        assert!(first.game_profile_action(Action::Confirm).is_err());
        assert_eq!(first.prefs.game_profiles[0].duration_s, 20);
        assert_eq!(fs::read(&first.profile.file).unwrap(), before);
        first.profile.save(&first.prefs).unwrap();
        assert_eq!(desktop(&dir).prefs.game_profiles[0].duration_s, 25);
    }

    #[test]
    fn invalid_names_settings_and_grants_cannot_be_loaded_or_saved() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = desktop(&dir);
        for exe in [
            "",
            ".exe",
            "game",
            "game.exe -play",
            "game.exe --other foo.exe",
            r"C:\Games\Game.exe",
            "../Game.exe",
            "x\ny.exe",
            "game\u{202e}.exe",
        ] {
            assert!(
                GameProfile::capture(exe, "Play", &app.prefs).is_err(),
                "{exe}"
            );
        }
        for name in ["", "  ", "first\nsecond", &"a".repeat(MAX_NAME + 1)] {
            assert!(GameProfile::capture("Game.exe", name, &app.prefs).is_err());
        }
        app.prefs.target = f64::NAN;
        assert!(app.game_profile_action(Action::Save).is_err());
        assert!(!app.profile.file.exists() && app.prefs.game_profiles.is_empty());
        app.prefs.target = 120.;
        app.game_profile_action(Action::Save).unwrap();
        let original: Value =
            serde_json::from_slice(&fs::read(&app.profile.file).unwrap()).unwrap();
        let mut duplicate = original["game_profiles"][0].clone();
        duplicate["executable"] = json!("GAME.EXE");
        let duplicates = json!({"game_profiles": [original["game_profiles"][0], duplicate]});
        fs::write(&app.profile.file, duplicates.to_string()).unwrap();
        assert!(app.profile.load().is_err());
        for (key, value) in [
            ("duration_s", json!(0)),
            ("delay_s", json!(61)),
            ("sensor_ms", json!(249)),
            ("target", json!(1001)),
            ("hud", json!(true)),
            ("launch", json!("other.exe")),
        ] {
            let mut damaged = original.clone();
            damaged["game_profiles"][0][key] = value;
            fs::write(&app.profile.file, damaged.to_string()).unwrap();
            assert!(app.profile.load().is_err(), "{key}");
            assert!(app.profile.save(&app.prefs).is_err());
            assert_eq!(
                fs::read_to_string(&app.profile.file).unwrap(),
                damaged.to_string()
            );
        }
    }

    #[test]
    fn a_running_session_blocks_apply() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = desktop(&dir);
        app.game_profile_action(Action::Save).unwrap();
        app.prefs.source = Source::Replay;
        app.prefs.delay_s = 60;
        app.toggle_capture();
        assert!(app.live.busy());
        assert!(app.game_profile_action(Action::Apply).is_err());
        assert_eq!(app.prefs.source, Source::Replay);
        assert_eq!(app.prefs.delay_s, 60);
    }
}
