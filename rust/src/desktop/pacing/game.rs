//! Opt-in launch settings. No game path or pending launch belongs in preferences.
use crate::desktop::theme::*;
use egui::Ui;

#[derive(Default)]
pub(super) struct GameCap {
    recipe: Recipe,
    #[cfg(windows)]
    launch: windows::Launch,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Recipe {
    #[default]
    Source,
    Godot,
    Dxvk3,
    Dxvk2,
}

/// Use the same tokens for preview, clipboard and process creation.
#[derive(PartialEq, Eq)]
enum Setting {
    Argument(&'static str, String),
    Environment(&'static str, String),
}

impl Recipe {
    fn setting(self, fps: f64) -> Option<Setting> {
        if !(1.0..=1000.0).contains(&fps) {
            return None;
        }
        let rate = fps.round() as u16;
        Some(match self {
            Self::Source => Setting::Argument("+fps_max", rate.to_string()),
            Self::Godot => Setting::Argument("--max-fps", rate.to_string()),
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
            Self::Godot => {
                "For games built with Godot 4.2 or later. The game can override this limit."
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
            Self::Argument(key, value) => format!("{key} {value}"),
            Self::Environment(key, value) => format!("{key}={value}"),
        }
    }

    #[cfg(any(windows, test))]
    fn command(&self, exe: &std::path::Path) -> std::process::Command {
        let mut cmd = std::process::Command::new(exe);
        cmd.current_dir(exe.parent().expect("absolute game path"));
        match self {
            Self::Argument(key, value) => cmd.arg(key).arg(value),
            Self::Environment(key, value) => cmd.env(key, value),
        };
        cmd
    }
}

impl GameCap {
    pub(super) fn draw(&mut self, ui: &mut Ui, fps: f64, busy: bool) {
        let response = ui.collapsing("Game frame limit at launch", |ui| {
            ui.horizontal_wrapped(|ui| {
                for (recipe, name) in [
                    (Recipe::Source, "Source"),
                    (Recipe::Godot, "Godot 4.2+"),
                    (Recipe::Dxvk3, "DXVK 3.x"),
                    (Recipe::Dxvk2, "DXVK 2.x"),
                ] {
                    if option(ui, name, self.recipe == recipe).clicked() {
                        self.recipe = recipe;
                    }
                }
            });
            small(ui, self.recipe.hint());
            let Some(setting) = self.recipe.setting(fps) else {
                ui.colored_label(colors(ui).gold, "Choose a frame limit from 1 to 1000 FPS.");
                return false;
            };
            ui.horizontal_wrapped(|ui| {
                let text = setting.text();
                ui.monospace(&text);
                let label = match setting {
                    Setting::Argument(..) => "Copy launch options",
                    Setting::Environment(..) => "Copy environment variable",
                };
                if ui.add(secondary(label)).clicked() {
                    ui.ctx().copy_text(text);
                }
                if fps.fract() != 0.0 {
                    small(ui, "Rounded to whole FPS for launch.");
                }
            });
            #[cfg(windows)]
            self.launch.draw(ui, setting, busy);
            #[cfg(not(windows))]
            small(ui, "Direct launch is available on Windows.");
            true
        });
        #[cfg(windows)]
        if busy || response.body_returned != Some(true) {
            self.launch.review = None;
        }
        #[cfg(not(windows))]
        let _ = (response, busy);
    }
}

/// Check the Windows spelling before touching the filesystem, including for paths
/// copied from Explorer. A program name is a guard against mistakes, not proof of trust.
#[cfg(any(windows, test))]
fn game_path(input: &str) -> anyhow::Result<&str> {
    use anyhow::{Context, ensure};
    const INVALID: &str = "Paste the full path to a local game .exe without arguments.";
    let input = input.trim_matches(' ');
    let path = input
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(input);
    let (drive, tail) = path.split_once(":\\").context(INVALID)?;
    ensure!(
        drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic(),
        INVALID
    );
    ensure!(
        !tail.contains(['/', ':', '"', '*', '?', '<', '>', '|'])
            && !tail.chars().any(|c| c.is_control()
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')),
        INVALID
    );
    let lower = tail.to_ascii_lowercase();
    for part in lower.split('\\') {
        ensure!(!part.is_empty() && !part.ends_with(['.', ' ']), INVALID);
        let base = part.split('.').next().unwrap_or_default().trim_end();
        let port = base
            .strip_prefix("com")
            .or_else(|| base.strip_prefix("lpt"));
        ensure!(
            !matches!(base, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
                && !port.is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s)),
            INVALID
        );
        ensure!(
            !matches!(
                part,
                "windows" | "system32" | "syswow64" | "sysnative" | "winsxs"
            ),
            "Choose the game itself outside Windows system folders."
        );
    }
    let name = lower.rsplit('\\').next().unwrap_or_default();
    let stem = name.strip_suffix(".exe").context(INVALID)?;
    ensure!(
        !stem.is_empty() && !stem.ends_with(['.', ' ']) && !stem.contains(".exe "),
        INVALID
    );
    const TOOLS: &str = "
        cmd command powershell powershell_ise pwsh pwsh-preview conhost wt wsl sh bash zsh git-bash
        cscript wscript mshta rundll32 regsvr32 msiexec reg schtasks taskkill taskmgr explorer mmc
        runas control msconfig robocopy sc net netsh diskpart shutdown cmdkey certutil curl wget
        node py pyw perl ruby java javaw dotnet msbuild cargo rustup rustc git notepad
        setup install uninstall launcher steam epicgameslauncher rustcap rustcap-cli rustcap-mcp";
    ensure!(
        !TOOLS.split_ascii_whitespace().any(|tool| tool == stem)
            && !["python", "presentmon", "cx-presentmon"]
                .iter()
                .any(|&s| stem.starts_with(s))
            && ![".cmd", ".bat", ".ps1", ".vbs", ".js", ".lnk", ".exe"]
                .iter()
                .any(|&s| stem.ends_with(s)),
        "Choose the game executable itself. Shells, tools and launchers are unsupported."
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

    fn inspect(input: &str, setting: Setting) -> Result<(Review, File)> {
        let input = game_path(input)?;
        let drive = [input.as_bytes()[0], b':', b'\\', 0].map(u16::from);
        // SAFETY: drive is a live, NUL-terminated drive root.
        let kind = unsafe { GetDriveTypeW(drive.as_ptr()) };
        // DRIVE_REMOVABLE, DRIVE_FIXED or DRIVE_RAMDISK from WinBase.h.
        ensure!(matches!(kind, 2 | 3 | 6), "Choose a game on a local drive.");
        let path = Path::new(input);
        // Walk from the root so an intermediate junction cannot redirect the next lookup.
        let parts: Vec<_> = path.ancestors().collect();
        for part in parts.into_iter().rev() {
            let meta = fs::symlink_metadata(part).context("Check that the game path exists")?;
            let blocked = FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
            ensure!(
                meta.file_attributes() & blocked == 0,
                "Choose a locally stored game without links or junctions."
            );
        }
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .open(path)
            .context("Cannot open the game executable")?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "Choose a regular game file."
        );
        // Resolve short names too, and check the exact path displayed on the confirmation.
        let full = fs::canonicalize(path)?;
        let full = full.to_str().context("The game path cannot be displayed")?;
        let exe = PathBuf::from(game_path(full.strip_prefix(r"\\?\").unwrap_or(full))?);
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
        fn launch(self, path: &str, setting: Setting) -> Result<u32> {
            // Keep the file open against writes and replacement through spawn.
            let (current, _file) = inspect(path, setting)?;
            ensure!(current == self, "The executable changed. Review it again.");
            let child = self
                .setting
                .command(&self.exe)
                .spawn()
                .context("Launch failed")?;
            Ok(child.id())
        }
    }

    impl Launch {
        pub(super) fn draw(&mut self, ui: &mut Ui, setting: Setting, busy: bool) {
            if busy || self.review.as_ref().is_some_and(|r| r.setting != setting) {
                self.review = None;
            }
            if busy {
                small(ui, "Finish the current session before launching a game.");
            } else if let Some(review) = &self.review {
                ui.label(egui::RichText::new(review.exe.display().to_string()).monospace());
                small(
                    ui,
                    "Only run a game you trust. It inherits RustCap’s permissions. The game may ignore the limit.",
                );
                ui.horizontal_wrapped(|ui| {
                    if ui.add(secondary("Cancel")).clicked() {
                        self.review = None;
                    } else if ui.add(action(ui, "Launch once")).clicked()
                        && let Some(review) = self.review.take()
                    {
                        self.result = Some(review.launch(&self.path, setting));
                    }
                });
            } else {
                small(
                    ui,
                    "For direct launch, paste a trusted game executable. If a launcher is required, use its options instead.",
                );
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            field(&mut self.path)
                                .desired_width(360.)
                                .hint_text(r"D:\Games\Game.exe"),
                        )
                        .changed()
                    {
                        self.result = None;
                    }
                    if ui
                        .add_enabled(!self.path.is_empty(), secondary("Review launch"))
                        .clicked()
                    {
                        self.result = None;
                        match inspect(&self.path, setting) {
                            Ok((review, _)) => self.review = Some(review),
                            Err(error) => self.result = Some(Err(error)),
                        }
                    }
                });
            }
            if let Some(result) = &self.result {
                match result {
                    Ok(pid) => small(
                        ui,
                        format!("Started process {pid}. Check the frame rate in game."),
                    ),
                    Err(error) => ui.colored_label(colors(ui).red, format!("{error:#}")),
                };
            }
        }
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
    fn native_options_use_two_arguments_and_no_environment_changes() {
        for (recipe, key) in [(Recipe::Source, "+fps_max"), (Recipe::Godot, "--max-fps")] {
            let setting = recipe.setting(119.88).unwrap();
            assert_eq!(setting.text(), format!("{key} 120"));
            let cmd = setting.command(game());
            assert_eq!(cmd.get_program(), game().as_os_str());
            assert_eq!(cmd.get_current_dir(), game().parent());
            assert_eq!(
                cmd.get_args().collect::<Vec<_>>(),
                [OsStr::new(key), OsStr::new("120")]
            );
            assert_eq!(cmd.get_envs().count(), 0);
        }
    }

    #[test]
    fn dxvk_sets_exactly_one_child_variable_without_arguments() {
        for (recipe, key, value) in [
            (Recipe::Dxvk2, "DXVK_FRAME_RATE", "144"),
            (Recipe::Dxvk3, "DXVK_CONFIG", "dxvk.maxFrameRate=144"),
        ] {
            let setting = recipe.setting(144.).unwrap();
            assert_eq!(setting.text(), format!("{key}={value}"));
            let cmd = setting.command(game());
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
    fn invalid_limits_never_turn_into_an_uncap_request() {
        for fps in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            -1.,
            0.,
            0.9,
            1000.1,
        ] {
            assert!(Recipe::Source.setting(fps).is_none());
        }
        assert_eq!(Recipe::Godot.setting(1.).unwrap().text(), "--max-fps 1");
        assert_eq!(
            Recipe::Source.setting(1000.).unwrap().text(),
            "+fps_max 1000"
        );
    }

    #[test]
    fn explorer_paths_are_accepted_without_a_command_line() {
        let path = r"F:\Games & more\Étoile 3\Game.EXE";
        assert_eq!(game_path(path).unwrap(), path);
        assert_eq!(game_path(&format!(" \"{path}\" ")).unwrap(), path);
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
            r"F:\Steam.exe",
        ] {
            assert!(game_path(input).is_err(), "{input:?}");
        }
    }
}
