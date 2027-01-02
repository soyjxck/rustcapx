//! Opt-in launch settings. No game path or pending launch belongs in preferences.
use super::{Desktop, caption, copy_button};
use crate::desktop::{language::Language, ui::*};
use gpui::{Context as UiContext, Div, prelude::*};

#[derive(Default)]
pub(super) struct GameCap {
    recipe: Recipe,
    pub(super) open: bool,
    #[cfg(windows)]
    launch: windows::Launch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Recipe {
    #[default]
    Source,
    Unreal,
    CryEngine,
    IoQuake3,
    Godot,
    Apex,
    Reforger,
    VrChat,
    Dxvk3,
    Dxvk2,
}

type RecipeGroup = (&'static str, &'static [(Recipe, &'static str)]);

const GROUPS: &[RecipeGroup] = &[
    (
        "Engine",
        &[
            (Recipe::Source, "Source"),
            (Recipe::Unreal, "Unreal Engine 5"),
            (Recipe::CryEngine, "CryEngine"),
            (Recipe::IoQuake3, "ioquake3"),
            (Recipe::Godot, "Godot 4.2+"),
        ],
    ),
    (
        "Launcher only",
        &[
            (Recipe::Apex, "Apex Legends"),
            (Recipe::Reforger, "Arma Reforger"),
            (Recipe::VrChat, "VRChat"),
        ],
    ),
    (
        "Renderer",
        &[(Recipe::Dxvk3, "DXVK 3.x"), (Recipe::Dxvk2, "DXVK 2.x")],
    ),
];

/// Use the same tokens for preview, clipboard and process creation.
#[derive(PartialEq, Eq)]
enum Setting {
    Arguments(Vec<String>),
    LauncherOnly(String),
    Environment(&'static str, String),
}

impl Recipe {
    fn setting(self, fps: f64) -> Option<Setting> {
        if !(1.0..=1000.0).contains(&fps) {
            return None;
        }
        let rate = fps.round() as u16;
        Some(match self {
            Self::Source => Setting::Arguments(vec!["+fps_max".into(), rate.to_string()]),
            // Set the frame cap via the device profile. -FPS would change simulation timing.
            // https://dev.epicgames.com/community/learning/tutorials/qEzo/unreal-engine-profiling-with-purpose-performance-lessons-from-a-real-unreal-project
            // https://dev.epicgames.com/documentation/en-us/unreal-engine/unreal-engine-console-variables-reference
            Self::Unreal => Setting::Arguments(vec![format!("-DPCVars=t.MaxFPS={rate}")]),
            // https://www.cryengine.com/docs/static/engines/cryengine-3/categories/1114113/pages/12746775
            // https://www.cryengine.com/docs/static/engines/cryengine-3/categories/9895942/pages/9215965
            Self::CryEngine => Setting::Arguments(vec!["+sys_MaxFPS".into(), rate.to_string()]),
            // https://github.com/ioquake/ioq3/blob/main/README.md
            Self::IoQuake3 => {
                Setting::Arguments(vec!["+set".into(), "com_maxfps".into(), rate.to_string()])
            }
            Self::Godot => Setting::Arguments(vec!["--max-fps".into(), rate.to_string()]),
            // https://help.ea.com/en/articles/apex-legends/change-and-cap-fps/
            Self::Apex => Setting::LauncherOnly(format!("+fps_max {rate}")),
            // https://community.bistudio.com/wiki/Arma_Reforger:Startup_Parameters#maxFPS
            Self::Reforger => Setting::LauncherOnly(format!("-maxFPS {rate}")),
            // https://docs.vrchat.com/docs/launch-options
            Self::VrChat => Setting::LauncherOnly(format!("--fps={rate}")),
            // DXVK 3.0 removed DXVK_FRAME_RATE. Use its inline configuration instead.
            Self::Dxvk3 => Setting::Environment("DXVK_CONFIG", format!("dxvk.maxFrameRate={rate}")),
            Self::Dxvk2 => Setting::Environment("DXVK_FRAME_RATE", rate.to_string()),
        })
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Source => {
                "For Source games that accept +fps_max. Some games clamp or save this value."
            }
            Self::Unreal => {
                "For UE5 builds that allow device profile overrides. Retail builds may ignore the option or replace it with the in-game limit."
            }
            Self::CryEngine => {
                "For CryEngine games that accept sys_MaxFPS with VSync off. Some games restrict console variables."
            }
            Self::IoQuake3 => {
                "For ioquake3 and compatible Quake III clients. The game may save the limit. Timer precision can affect the actual rate."
            }
            Self::Godot => {
                "For games built with Godot 4.2 or later. The game can override this limit."
            }
            Self::Apex => {
                "Use Steam Launch Options or EA app → View properties → Advanced launch options. Check Performance Display in game."
            }
            Self::Reforger => {
                "Prefer the FPS limit in Video Settings. To set the client limit at startup instead, copy this to Steam Launch Options."
            }
            Self::VrChat => {
                "Use Steam Launch Options for VRChat on PC. This game-specific option overrides the default cap. In VR the default follows the headset."
            }
            Self::Dxvk3 => {
                "Only for games already using DXVK 3.x. Replaces DXVK_CONFIG for this launch and its child processes."
            }
            Self::Dxvk2 => {
                "Only for games already using DXVK 2.x. This launch and its child processes inherit the variable. DXVK 3.0 removed it."
            }
        }
    }
}

impl Setting {
    fn text(&self) -> String {
        match self {
            Self::Arguments(args) => args.join(" "),
            Self::LauncherOnly(text) => text.clone(),
            Self::Environment(key, value) => format!("{key}={value}"),
        }
    }

    #[cfg(any(windows, test))]
    fn command(&self, exe: &std::path::Path) -> Option<std::process::Command> {
        let mut cmd = std::process::Command::new(exe);
        cmd.current_dir(exe.parent()?);
        match self {
            Self::Arguments(args) => cmd.args(args),
            Self::LauncherOnly(_) => return None,
            Self::Environment(key, value) => cmd.env(key, value),
        };
        Some(cmd)
    }
}

impl GameCap {
    fn select(&mut self, recipe: Recipe) {
        if self.recipe != recipe {
            self.recipe = recipe;
            #[cfg(windows)]
            self.launch.clear_review_and_result();
        }
    }

    pub(super) fn toggle(&mut self) {
        self.open = !self.open;
        #[cfg(windows)]
        if !self.open {
            self.launch.review = None;
        }
    }

    pub(super) fn draw(
        &mut self,
        fps: f64,
        busy: bool,
        lang: Language,
        cx: &mut UiContext<Desktop>,
    ) -> Div {
        let pal = colors(cx);
        let mut body = col().gap_2()
            .child(heading(lang.text("Game frame limit at launch"), pal))
            .child(caption(lang.text("Prefer the game's built-in FPS limit. Use one limiter at a time. Simulation policies apply only to RustCapX."), pal));
        for &(group, recipes) in GROUPS {
            let mut choices = row()
                .flex_wrap()
                .child(caption(lang.text(group), pal).min_w(px(110.)));
            for &(recipe, name) in recipes {
                choices = choices.child(
                    choice(
                        ("pace-recipe", recipe as usize),
                        name,
                        self.recipe == recipe,
                        true,
                        cx,
                        move |app| app.pacer.game.select(recipe),
                    )
                    .help(lang.text(recipe.hint())),
                );
            }
            body = body.child(choices);
        }
        body = body.child(caption(lang.text(self.recipe.hint()), pal));
        let setting = self.recipe.setting(fps);
        #[cfg(windows)]
        if busy || matches!(setting, None | Some(Setting::LauncherOnly(_))) {
            self.launch.review = None;
        }
        let Some(setting) = setting else {
            return body.child(label(
                lang.text("Choose a frame limit from 1 to 1000 FPS."),
                13.,
                pal.gold,
            ));
        };
        let copy_label = match setting {
            Setting::Arguments(_) | Setting::LauncherOnly(_) => lang.text("Copy launch options"),
            Setting::Environment(..) => lang.text("Copy environment variable"),
        };
        let text = setting.text();
        let mut options = row()
            .flex_wrap()
            .child(label(text.clone(), 14., pal.text).font_family("Consolas"))
            .child(copy_button("pace-copy-game", copy_label, text, cx));
        if fps.fract() != 0.0 {
            options = options.child(caption(
                lang.message(
                    "Rounded to {} FPS for launch. The analysis target stays unchanged.",
                    [fps.round().to_string()],
                ),
                pal,
            ));
        }
        body = body.child(options)
            .child(caption(lang.text("Record gameplay and use Check a recorded frame limit with the launch FPS. A game can ignore the request."),pal))
            .child(caption(lang.text(if matches!(setting, Setting::Environment(..)) {
                "Only paste this into a launcher that accepts environment variables. Steam’s Windows Launch Options field takes arguments."
            } else {
                "In Steam, open Properties → General → Launch Options. Remove the option to stop requesting the cap. Use the approved launcher for protected games."
            }),pal));
        if matches!(setting, Setting::LauncherOnly(_)) {
            return body;
        }
        body.child(self.launch.draw(setting, busy, lang, cx))
    }
}

pub(super) fn guide(lang: Language, pal: Palette) -> Div {
    col().gap_1()
        .child(heading(lang.text("In-game FPS limits"), pal))
        .child(caption(lang.message("Choose a foreground limit in the game. Set {} above to the same value, record gameplay, then open {}.", [lang.text("Target FPS").into(), lang.text("Check a recorded frame limit").into()]), pal))
        // https://store.epicgames.com/news/fortnite-on-pc-best-settings-for-competitive-play-in-2026?lang=en-US
        .child(caption(lang.text("Fortnite → Settings → Video → Display → Frame Rate Limit"), pal))
        // https://www.epicgames.com/help/c-37599050/c-32343914/fps-rocket-league-a10445751
        .child(caption(lang.text("Rocket League → Settings → Video → Frames Per Second"), pal))
        // https://wiki.guildwars2.com/wiki/Options#Graphics_Options
        .child(caption(lang.text("Guild Wars 2 → Options → Graphics Options → Display → Frame Limiter"), pal))
        // https://devforum.roblox.com/t/introducing-the-maximum-framerate-setting/2995965
        .child(caption(lang.text("Roblox on Windows → Settings → Maximum Framerate"), pal))
        // https://worldofwarcraft.blizzard.com/en-us/news/23814292/hotfixes-november-7-2022
        .child(caption(lang.text("World of Warcraft → Options → Graphics → Max Foreground FPS"), pal))
        .child(caption(lang.text("For other games, look for a gameplay FPS limit in Video or Graphics. Menu and background limits can be separate."), pal))
}

/// Check the Windows spelling before touching the filesystem, including for paths
/// copied from Explorer. A program name is a guard against mistakes, not proof of trust.
#[cfg(any(windows, test))]
fn game_path(input: &str, lang: Language) -> anyhow::Result<&str> {
    use anyhow::{Context, ensure};
    let invalid = lang.text("Paste the full path to a local game .exe without arguments.");
    let input = input.trim_matches(' ');
    let path = input
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(input);
    let (drive, tail) = path.split_once(":\\").context(invalid)?;
    ensure!(
        drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic(),
        invalid
    );
    ensure!(
        !tail.contains(['/', ':', '"', '*', '?', '<', '>', '|'])
            && !tail.chars().any(|c| c.is_control()
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')),
        invalid
    );
    let lower = tail.to_ascii_lowercase();
    for part in lower.split('\\') {
        ensure!(!part.is_empty() && !part.ends_with(['.', ' ']), invalid);
        let base = part.split('.').next().unwrap_or_default().trim_end();
        let port = base
            .strip_prefix("com")
            .or_else(|| base.strip_prefix("lpt"));
        ensure!(
            !matches!(base, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
                && !port.is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s)),
            invalid
        );
        ensure!(
            !matches!(
                part,
                "windows" | "system32" | "syswow64" | "sysnative" | "winsxs"
            ),
            lang.text("Choose the game itself outside Windows system folders.")
        );
    }
    let name = lower.rsplit('\\').next().unwrap_or_default();
    let stem = name.strip_suffix(".exe").context(invalid)?;
    ensure!(
        !stem.is_empty() && !stem.ends_with(['.', ' ']) && !stem.contains(".exe "),
        invalid
    );
    // Guard against accidentally using a generic engine preset for a launcher-only title.
    ensure!(
        !matches!(
            stem,
            "r5apex"
                | "r5apex_dx12"
                | "armareforger"
                | "armareforgersteam"
                | "vrchat"
                | "start_protected_game"
        ),
        lang.text("Use the game's approved launcher and copy the matching launch option.")
    );
    const TOOLS: &str = "
        cmd command powershell powershell_ise pwsh pwsh-preview conhost wt wsl sh bash zsh git-bash
        cscript wscript mshta rundll32 regsvr32 msiexec reg schtasks taskkill taskmgr explorer mmc
        runas control msconfig robocopy sc net netsh diskpart shutdown cmdkey certutil curl wget
        node py pyw perl ruby java javaw dotnet msbuild cargo rustup rustc git notepad
        setup install uninstall launcher steam epicgameslauncher
        rustcap rustcap-cli rustcap-mcp rustcapx rustcapx-cli rustcapx-mcp";
    ensure!(
        !TOOLS.split_ascii_whitespace().any(|tool| tool == stem)
            && !["python", "presentmon", "cx-presentmon"]
                .iter()
                .any(|&s| stem.starts_with(s))
            && ![".cmd", ".bat", ".ps1", ".vbs", ".js", ".lnk", ".exe"]
                .iter()
                .any(|&s| stem.ends_with(s)),
        lang.text(
            "Choose the game executable itself. Shells, tools and launchers are unsupported."
        )
    );
    Ok(path)
}

#[cfg(windows)]
mod windows {
    use super::*;
    use anyhow::{Context, Result, ensure};
    use std::{
        fs::{self, File, OpenOptions},
        os::windows::fs::{MetadataExt, OpenOptionsExt},
        path::{Path, PathBuf},
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, GetDriveTypeW,
    };

    #[derive(Default)]
    pub(super) struct Launch {
        path: String,
        pub(super) review: Option<Review>,
        result: Option<Result<u32>>,
    }

    #[derive(PartialEq)]
    pub(super) struct Review {
        exe: PathBuf,
        modified: u64,
        size: u64,
        setting: Setting,
    }

    fn inspect(input: &str, setting: Setting, lang: Language) -> Result<(Review, File)> {
        let input = game_path(input, lang)?;
        let drive = [input.as_bytes()[0], b':', b'\\', 0].map(u16::from);
        // SAFETY: drive is a live, NUL-terminated drive root.
        let kind = unsafe { GetDriveTypeW(drive.as_ptr()) };
        // DRIVE_REMOVABLE, DRIVE_FIXED or DRIVE_RAMDISK from WinBase.h.
        ensure!(
            matches!(kind, 2 | 3 | 6),
            lang.text("Choose a game on a local drive.")
        );
        let path = Path::new(input);
        // Walk from the root so an intermediate junction cannot redirect the next lookup.
        let parts: Vec<_> = path.ancestors().collect();
        for part in parts.into_iter().rev() {
            let meta =
                fs::symlink_metadata(part).context(lang.text("Check that the game path exists"))?;
            let blocked = FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
            ensure!(
                meta.file_attributes() & blocked == 0,
                lang.text("Choose a locally stored game without links or junctions.")
            );
        }
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .open(path)
            .context(lang.text("Cannot open the game executable"))?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            lang.text("Choose a regular game file.")
        );
        // Resolve short names too, and check the exact path displayed on the confirmation.
        let full = fs::canonicalize(path)?;
        let full = full
            .to_str()
            .context(lang.text("The game path cannot be displayed"))?;
        let exe = PathBuf::from(game_path(full.strip_prefix(r"\\?\").unwrap_or(full), lang)?);
        Ok((
            Review {
                exe,
                modified: meta.last_write_time(),
                size: meta.file_size(),
                setting,
            },
            file,
        ))
    }

    impl Review {
        fn launch(self, path: &str, setting: Setting, lang: Language) -> Result<u32> {
            // Keep the file open against writes and replacement through spawn.
            let (current, _file) = inspect(path, setting, lang)?;
            ensure!(
                current == self,
                lang.text("The executable changed. Review it again.")
            );
            let child = self
                .setting
                .command(&self.exe)
                .context(lang.text("Use the game's launcher for this option."))?
                .spawn()
                .context(lang.text("Launch failed"))?;
            Ok(child.id())
        }
    }

    impl Launch {
        pub(super) fn clear_review_and_result(&mut self) {
            self.review = None;
            self.result = None;
        }

        // Event handlers must re-check the live state. A capture shortcut or a
        // settings change can arrive between rendering the button and a click.
        fn current_setting(app: &mut Desktop) -> Option<Setting> {
            let busy = app.live.busy() || app.pacer.timer_active();
            let game = &mut app.pacer.game;
            if !busy
                && game.open
                && app.page == crate::desktop::Page::Pacer
                && let Some(setting) = game.recipe.setting(app.prefs.target)
                && !matches!(setting, Setting::LauncherOnly(_))
            {
                return Some(setting);
            }
            game.launch.review = None;
            None
        }

        fn request_review(app: &mut Desktop) {
            let Some(setting) = Self::current_setting(app) else {
                return;
            };
            let launch = &mut app.pacer.game.launch;
            launch.clear_review_and_result();
            match inspect(&launch.path, setting, app.prefs.language) {
                Ok((review, _)) => launch.review = Some(review),
                Err(error) => launch.result = Some(Err(error)),
            }
        }

        fn confirm(app: &mut Desktop) {
            let Some(setting) = Self::current_setting(app) else {
                return;
            };
            let launch = &mut app.pacer.game.launch;
            if let Some(review) = launch.review.take().filter(|r| r.setting == setting) {
                launch.result = Some(review.launch(&launch.path, setting, app.prefs.language));
            }
        }

        pub(super) fn draw(
            &mut self,
            setting: Setting,
            busy: bool,
            lang: Language,
            cx: &mut UiContext<Desktop>,
        ) -> Div {
            let pal = colors(cx);
            if busy || self.review.as_ref().is_some_and(|r| r.setting != setting) {
                self.review = None;
            }
            let mut body = col().gap_2();
            if busy {
                body = body.child(caption(
                    lang.text("Finish the current session before launching a game."),
                    pal,
                ));
            } else if let Some(review) = &self.review {
                body = body
                    .child(label(review.exe.display().to_string(), 14., pal.text).font_family("Consolas"))
                    .child(label(lang.text("Only run a game you trust. It inherits RustCapX’s permissions. The game may ignore the limit."), 13., pal.gold))
                    .child(row().flex_wrap()
                        .child(button("pace-cancel-launch", lang.text("Cancel"), false, true, cx, |app| app.pacer.game.launch.review = None))
                        .child(button("pace-confirm-launch", lang.text("Launch once"), true, true, cx, Self::confirm)));
            } else {
                body = body
                    .child(caption(lang.text("For direct launch, run RustCapX as a normal user and paste a trusted game executable that supports standalone play."), pal))
                    .child(row().flex_wrap()
                        .child(input("pace-game-path", self.path.clone(), (lang.text("Game executable"), r"D:\Games\Game.exe"), cx, |app, path| {
                            let launch = &mut app.pacer.game.launch;
                            launch.path = path;
                            launch.clear_review_and_result();
                        }).min_w(px(280.)))
                        .child(button("pace-review-launch", lang.text("Review launch"), false, !self.path.is_empty(), cx, Self::request_review)));
            }
            if let Some(result) = &self.result {
                body = body.child(match result {
                    Ok(pid) => caption(
                        lang.message(
                            "Started process {}. Check the frame rate in game.",
                            [pid.to_string()],
                        ),
                        pal,
                    ),
                    Err(error) => label(format!("{error:#}"), 13., pal.red),
                });
            }
            body
        }
    }

    #[cfg(test)]
    #[test]
    fn a_busy_session_or_collapsed_panel_discards_launch_review() {
        let mut app = Desktop::default();
        app.select_page(crate::desktop::Page::Pacer);
        app.pacer.game.toggle();
        app.prefs.target = 120.;
        let review = || Review {
            exe: PathBuf::from(r"F:\Games\Game.exe"),
            modified: 1,
            size: 42,
            setting: Recipe::Source.setting(120.).unwrap(),
        };
        app.pacer.game.launch.review = Some(review());
        let (_tx, rx) = std::sync::mpsc::sync_channel(1);
        app.pacer.timer.pending = Some(rx);
        assert!(Launch::current_setting(&mut app).is_none());
        assert!(app.pacer.game.launch.review.is_none());
        app.pacer.game.launch.review = Some(review());
        app.pacer.game.toggle();
        assert!(app.pacer.game.launch.review.is_none());
    }

    #[cfg(test)]
    #[test]
    fn switching_to_a_launcher_only_game_discards_pending_confirmation() {
        let mut cap = GameCap::default();
        cap.launch.review = Some(Review {
            exe: PathBuf::from(r"F:\Games\Game.exe"),
            modified: 1,
            size: 42,
            setting: Recipe::Source.setting(120.).unwrap(),
        });
        cap.launch.result = Some(Ok(123));
        // Both presets display +fps_max 120. A review must never survive the round trip.
        cap.select(Recipe::Apex);
        cap.select(Recipe::Source);
        assert!(cap.launch.review.is_none());
        assert!(cap.launch.result.is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsStr, path::Path};

    // Synthetic paths only. Inspect Command without consulting the OS or starting a process.
    fn game() -> &'static Path {
        if cfg!(windows) {
            Path::new(r"F:\Games & more\One Game\Game.EXE")
        } else {
            Path::new("/Games & more/One Game/Game.EXE")
        }
    }

    #[test]
    fn localized_launch_hints_keep_game_names_and_command_arguments_intact() {
        let game_path_text = r"F:\Games\Capture\Settings.exe";
        for language in Language::ALL {
            assert_eq!(game_path(game_path_text, language).unwrap(), game_path_text);
            assert_eq!(
                game_path("Relative.exe", language).unwrap_err().to_string(),
                language.text("Paste the full path to a local game .exe without arguments.")
            );
            for &(_, recipes) in GROUPS {
                for &(recipe, game_name) in recipes {
                    assert_eq!(language.text(game_name), game_name);
                    if language != Language::English {
                        assert_ne!(language.text(recipe.hint()), recipe.hint());
                    }
                }
            }
            assert!(language.text(Recipe::Source.hint()).contains("+fps_max"));
            assert!(language.text(Recipe::Dxvk3.hint()).contains("DXVK_CONFIG"));
        }
    }

    #[test]
    fn engine_options_preserve_argument_boundaries_and_leave_environment_alone() {
        let options: &[(Recipe, &[&str])] = &[
            (Recipe::Source, &["+fps_max", "120"]),
            (Recipe::Unreal, &["-DPCVars=t.MaxFPS=120"]),
            (Recipe::CryEngine, &["+sys_MaxFPS", "120"]),
            (Recipe::IoQuake3, &["+set", "com_maxfps", "120"]),
            (Recipe::Godot, &["--max-fps", "120"]),
        ];
        for &(recipe, expected) in options {
            let setting = recipe.setting(119.88).unwrap();
            assert_eq!(setting.text(), expected.join(" "));
            let cmd = setting.command(game()).unwrap();
            assert_eq!(cmd.get_program(), game().as_os_str());
            assert_eq!(cmd.get_current_dir(), game().parent());
            assert!(cmd.get_args().eq(expected.iter().map(OsStr::new)));
            assert_eq!(cmd.get_envs().count(), 0);
        }
    }

    #[test]
    fn launcher_only_options_can_never_produce_a_direct_command() {
        for (recipe, expected) in [
            (Recipe::Apex, "+fps_max 144"),
            (Recipe::Reforger, "-maxFPS 144"),
            (Recipe::VrChat, "--fps=144"),
        ] {
            let setting = recipe.setting(143.5).unwrap();
            assert_eq!(setting.text(), expected);
            assert!(setting.command(game()).is_none(), "{recipe:?}");
        }
        // Even if the text is identical, switching to Apex invalidates a Source review.
        assert!(Recipe::Source.setting(144.) != Recipe::Apex.setting(144.));
    }

    #[test]
    fn dxvk_sets_exactly_one_child_variable_without_arguments() {
        for (recipe, key, value) in [
            (Recipe::Dxvk2, "DXVK_FRAME_RATE", "144"),
            (Recipe::Dxvk3, "DXVK_CONFIG", "dxvk.maxFrameRate=144"),
        ] {
            let setting = recipe.setting(144.).unwrap();
            assert_eq!(setting.text(), format!("{key}={value}"));
            let cmd = setting.command(game()).unwrap();
            assert_eq!(cmd.get_program(), game().as_os_str());
            assert_eq!(cmd.get_current_dir(), game().parent());
            assert_eq!(cmd.get_args().count(), 0);
            assert_eq!(
                cmd.get_envs().collect::<Vec<_>>(),
                [(OsStr::new(key), Some(OsStr::new(value)))]
            );
        }
    }

    #[test]
    fn every_option_validates_before_rounding_and_emits_only_whole_fps() {
        for &(_, recipes) in GROUPS {
            for &(recipe, _) in recipes {
                for fps in [
                    f64::NAN,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    -1.,
                    0.,
                    0.9999,
                    1000.0001,
                ] {
                    assert!(recipe.setting(fps).is_none(), "{recipe:?} {fps}");
                }
                for (fps, expected) in [
                    (1., "1"),
                    (59.49, "59"),
                    (59.5, "60"),
                    (999.999, "1000"),
                    (1000., "1000"),
                ] {
                    let text = recipe.setting(fps).unwrap().text();
                    assert_eq!(text.rsplit([' ', '=']).next(), Some(expected), "{text}");
                }
            }
        }
    }

    #[test]
    fn explorer_paths_are_accepted_without_a_command_line() {
        let path = r"F:\Games & more\Étoile 3\Game.EXE";
        assert_eq!(game_path(path, Language::English).unwrap(), path);
        assert_eq!(
            game_path(&format!(" \"{path}\" "), Language::English).unwrap(),
            path
        );
        for input in [
            "game.exe",
            r"F:Game.exe",
            r"\Game.exe",
            r"\\server\dir\game.exe",
            r"\\?\F:\game.exe",
            r"\\.\F:\game.exe",
            "//server/share/game.exe",
            r"F:\..\Game.exe",
            r"F:\Games.\Game.exe",
            r"F:\Games\Game.exe:payload.exe",
            r"F:\Games\NUL.exe",
            r"F:\LPT1\game.exe",
            r"F:\Games\game.exe --extra",
            r"F:\Games\game.exe --extra other.exe",
            r#""F:\Games\game.exe" --extra "other.exe""#,
            "F:\\game\u{202e}.exe",
            r"F:\game.cmd",
            r"F:\game.ps1",
            r"F:\game.bat.exe",
            r"F:\Games\game.lnk",
            r"F:\cMd.ExE",
            r"F:\Games\PowerShell.exe",
            r"F:\Games\pwsh.exe",
            r"F:\wscript.exe",
            r"F:\Games\python3.exe",
            r"F:\Windows\OtherTool.exe",
            r"F:\rundll32.exe",
            r"F:\PresentMon-2.4.exe",
            r"F:\rustcap.exe",
            r"F:\rustcapx.exe",
            r"F:\Steam.exe",
            r"F:\Games\r5Apex.exe",
            r"F:\Games\r5apex_dx12.exe",
            r"F:\Games\ArmaReforger.exe",
            r"F:\Games\ArmaReforgerSteam.exe",
            r"F:\Games\VRChat.exe",
            r"F:\Games\start_protected_game.exe",
        ] {
            assert!(game_path(input, Language::English).is_err(), "{input:?}");
        }
    }
}
