//! A game name groups presets. It is never a path, process selector or launch request.
use super::{
    Desktop,
    language::Language,
    library::library_tip,
    settings::{Preferences, Profile, Source, rate_text, validate_capture},
    ui::*,
};
use crate::{model::Timing, overlay};
use anyhow::{Context as _, Result, ensure};
use gpui::{Context, Div, prelude::*};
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

    fn summary(&self, lang: Language) -> String {
        lang.message(
            "{}  ·  {} s capture  ·  {} s delay  ·  {} ms sensors  ·  {} FPS",
            [
                lang.text(self.source.name()).into(),
                self.duration_s.to_string(),
                self.delay_s.to_string(),
                self.sensor_ms.to_string(),
                rate_text(self.target),
            ],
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
    show_saved: bool,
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

    fn select_profile(&mut self, game: &GameProfile) {
        self.executable.clone_from(&game.executable);
        self.name.clone_from(&game.name);
        self.show_saved = false;
    }
}

impl Desktop {
    pub(super) fn game_profile_settings(&self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let games = &self.prefs.game_profiles;
        let editor = &self.game_profiles;
        let mut panel = card(p).child(heading(lang.text("Game profiles"), p));
        if let Some(change) = &editor.pending {
            let game = &games[change.index];
            let (verb, confirm) = if change.replacement.is_some() {
                (lang.text("Replace"), lang.text("Confirm replacement"))
            } else {
                (lang.text("Delete"), lang.text("Confirm deletion"))
            };
            panel = panel
                .child(label(format!("{verb} “{}”?", game.label()), 14., p.text))
                .child(label(
                    format!("{}  ·  {}", lang.text("Saved"), game.summary(lang)),
                    13.,
                    p.muted,
                ));
            if let Some(new) = &change.replacement {
                panel = panel.child(label(
                    format!("{}  ·  {}", lang.text("New"), new.summary(lang)),
                    13.,
                    p.text,
                ));
            }
            return panel.child(
                row()
                    .flex_wrap()
                    .child(button(
                        "profile-cancel",
                        lang.text("Cancel"),
                        false,
                        true,
                        cx,
                        |app| app.request_profile_action(Action::Cancel),
                    ))
                    .child(button("profile-confirm", confirm, true, true, cx, |app| {
                        app.request_profile_action(Action::Confirm)
                    })),
            );
        }

        panel = panel.child(label(
            lang.text("Save capture settings, the editable overlay layout and the Pacer target. Applying a profile affects only this session. Choose the process separately in Capture."),
            13., p.muted,
        ));
        let selected = editor.selected(games);
        let mut fields = row().flex_wrap();
        if !games.is_empty() {
            fields = fields.child(fold(
                "profile-saved",
                format!("{} ({})", lang.text("Saved profiles"), games.len()),
                editor.show_saved,
                cx,
                |app| {
                    app.game_profiles.show_saved = !app.game_profiles.show_saved;
                },
            ));
        }
        fields = fields.child(
            input(
                "profile-executable",
                editor.executable.clone(),
                "Game.exe",
                cx,
                |app, value| {
                    app.game_profiles.executable = value.chars().take(MAX_EXE).collect();
                },
            )
            .flex_basis(px(205.)),
        );
        let record = self.selected();
        if let Some(exe) = record
            .data
            .runs
            .get(self.current.run)
            .filter(|run| !record.example && !run.is_synthetic())
            .and_then(|run| recording_executable(&run.id.application))
            .map(str::to_owned)
        {
            let tip = library_tip(exe.clone(), p);
            fields = fields.child(
                button(
                    "profile-recording",
                    lang.text("From recording"),
                    false,
                    true,
                    cx,
                    move |app| {
                        app.game_profiles
                            .choose_game(&exe, &app.prefs.game_profiles);
                        app.game_profiles.show_saved = false;
                    },
                )
                .tooltip(tip),
            );
        }
        fields = fields.child(
            input(
                "profile-name",
                editor.name.clone(),
                lang.text("Profile name"),
                cx,
                |app, value| {
                    app.game_profiles.name = value.chars().take(MAX_NAME).collect();
                },
            )
            .flex_basis(px(190.)),
        );
        panel = panel.child(fields);
        if editor.show_saved && !games.is_empty() {
            let mut list = super::list::column("profile-list", 184.);
            for (i, game) in games.iter().enumerate() {
                let text = game.label();
                list = list.child(
                    choice(
                        ("profile-select", i),
                        &text,
                        selected == Some(i),
                        true,
                        cx,
                        move |app| {
                            if let Some(game) = app.prefs.game_profiles.get(i) {
                                app.game_profiles.select_profile(game);
                            }
                        },
                    )
                    .justify_start()
                    .w_full()
                    .truncate()
                    .tooltip(library_tip(text, p)),
                );
            }
            panel = panel.child(list);
        }

        let mut actions = row().flex_wrap();
        if let Some(i) = selected {
            actions = actions
                .child(button(
                    "profile-apply",
                    lang.text("Apply profile"),
                    true,
                    !self.live.busy(),
                    cx,
                    |app| app.request_profile_action(Action::Apply),
                ))
                .child(button(
                    "profile-replace",
                    lang.text("Replace…"),
                    false,
                    true,
                    cx,
                    |app| app.request_profile_action(Action::Save),
                ))
                .child(button(
                    "profile-delete",
                    lang.text("Delete…"),
                    false,
                    true,
                    cx,
                    |app| app.request_profile_action(Action::Delete),
                ))
                .child(label(games[i].summary(lang), 13., p.muted));
            if self.live.busy() {
                actions = actions.child(label(
                    lang.text("Finish the current session first."),
                    13.,
                    p.gold,
                ));
            }
        } else {
            actions = actions.child(button(
                "profile-save",
                lang.text("Save profile"),
                true,
                true,
                cx,
                |app| app.request_profile_action(Action::Save),
            ));
        }
        panel.child(actions)
    }

    fn request_profile_action(&mut self, request: Action) {
        if let Err(error) = self.game_profile_action(request) {
            self.fail(error);
        }
    }

    fn game_profile_action(&mut self, request: Action) -> Result<()> {
        let editor = &mut self.game_profiles;
        let games = &self.prefs.game_profiles;
        let selected = editor.selected(games);
        let change = match request {
            Action::Apply => {
                ensure!(!self.live.busy(), "Finish the current session first.");
                let preset = games[selected.context("Select a game profile")?].clone();
                self.change_for_session(|prefs| preset.apply(prefs))?;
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
        let mut app = Desktop::default();
        app.game_profiles.executable = "Game.exe".into();
        app.game_profiles.name = "Benchmark".into();
        app.prefs = profile.load().unwrap();
        app.profile = profile;
        app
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

    #[gpui::test]
    fn reviewing_and_selecting_a_saved_profile_never_applies_it(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let view = cx.new(|_| desktop(&dir));
        view.update(cx, |app, cx| {
            begin_frame(Palette::new(app.prefs.appearance), cx);
            app.prefs.target = 60.;
            app.game_profile_action(Action::Save).unwrap();
            let before = fs::read(&app.profile.file).unwrap();
            app.prefs.target = 144.;
            app.game_profiles = Editor {
                show_saved: true,
                ..Default::default()
            };
            let _ = app.game_profile_settings(cx);
            app.game_profiles
                .select_profile(&app.prefs.game_profiles[0]);
            assert!(!app.game_profiles.show_saved);
            assert_eq!(
                app.game_profiles.selected(&app.prefs.game_profiles),
                Some(0)
            );
            for action in [Action::Save, Action::Delete] {
                app.request_profile_action(action);
                assert!(app.game_profiles.pending.is_some());
                let _ = app.game_profile_settings(cx);
                app.request_profile_action(Action::Cancel);
            }
            assert_eq!(app.prefs.target, 144.);
            assert_eq!(app.prefs.game_profiles[0].target, 60.);
            assert_eq!(fs::read(&app.profile.file).unwrap(), before);
            assert!(!app.live.busy() && app.hotkeys.is_none());
        });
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
        let saved = &desktop(&dir).prefs.game_profiles;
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
