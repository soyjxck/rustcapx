//! The PresentMon console: which executables are one, and the command line of a capture.

use super::{identity::Identity, system};
use anyhow::{Context, Result, bail, ensure};
use std::{fs::File, io::Read, path::Path, time::Duration};

/// PresentMon has about 1 MB. A file chosen by mistake is not read beyond this.
const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

/// Options every capture needs. PresentMon 1 lacks `qpc_time_ms`.
const REQUIRED: [&str; 7] = [
    "process_id",
    "output_stdout",
    "session_name",
    "qpc_time_ms",
    "no_track_input",
    "terminate_on_proc_exit",
    "terminate_after_timed",
];

/// Options that add columns or headroom where a build has them, as the desktop app uses them.
/// `write_display_metadata` is the newest and came with PresentMon 2.6.
const OPTIONAL: [(&str, Option<&str>); 4] = [
    ("track_frame_type", None),
    ("track_app_timing", None),
    ("write_display_metadata", None),
    ("set_circular_buffer_size", Some("4096")),
];

const PC_LATENCY: &str = "track_pc_latency";

/// A PresentMon console executable and the options it has.
///
/// PresentMon refuses to start over an option it does not know, and versions differ. It compares
/// its arguments with UTF-16 literals, so the file contains the name of every option it knows.
/// Looking for them there needs no trial run, and keeps a capture from starting a program that is
/// not PresentMon. On Windows nobody can change, rename or delete the file as long as this exists,
/// so keep it until PresentMon was started.
#[derive(Debug)]
pub(super) struct Console {
    image: Vec<u8>,
    file: Option<File>,
}

impl Console {
    /// Reads `executable`. It has to be the full path of an .exe file and is not searched for.
    pub fn open(executable: &Path) -> Result<Self> {
        let path = executable.display();
        let is_exe = executable
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
        ensure!(
            executable.is_absolute() && is_exe,
            "'{path}' is not the full path of a PresentMon executable"
        );
        let mut image = Vec::new();
        let file = system::open_unshared(executable)
            .and_then(|file| {
                (&file).take(MAX_IMAGE_BYTES).read_to_end(&mut image)?;
                Ok(file)
            })
            .with_context(|| format!("Could not read '{path}'"))?;
        let console = Self {
            image,
            file: Some(file),
        };
        if let Some(option) = REQUIRED.into_iter().find(|option| !console.knows(option)) {
            bail!("'{path}' is not a PresentMon 2 console executable. It has no option --{option}");
        }
        Ok(console)
    }

    pub(super) fn identity(&self) -> Identity {
        // A short read_to_end reached EOF. At the cap, confirm the length on the same
        // locked handle. An oversized build can still run with the usual option checks.
        let length = if self.image.len() as u64 == MAX_IMAGE_BYTES {
            self.file
                .as_ref()
                .and_then(|file| file.metadata().ok())
                .map(|m| m.len())
        } else {
            Some(self.image.len() as u64)
        };
        Identity::from_image(&self.image, length)
    }

    fn knows(&self, option: &str) -> bool {
        let literal: Vec<u8> = option
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        self.image
            .windows(literal.len())
            .any(|bytes| bytes[0] == literal[0] && bytes == literal)
    }

    /// The command line that records one process.
    ///
    /// The trace session gets a name of its own instead of taking over an existing one, which may
    /// belong to another program. PresentMon ends with the recorded process, and after `limit` in
    /// any case: if this program crashes, nothing else ends it. A job object could, but it would
    /// terminate PresentMon and thereby leave its trace session running.
    pub fn arguments(
        &self,
        pid: u32,
        session: &str,
        limit: Duration,
        pc_latency: bool,
    ) -> Result<Vec<String>> {
        ensure!(
            !pc_latency || self.knows(PC_LATENCY),
            "This PresentMon version cannot record the PC latency. Turn it off or use a newer one"
        );
        let mut arguments = Vec::new();
        let mut add = |option: &str, value: Option<String>| {
            arguments.push(format!("--{option}"));
            arguments.extend(value);
        };
        add("process_id", Some(pid.to_string()));
        add("output_stdout", None);
        add("session_name", Some(session.to_owned()));
        add("qpc_time_ms", None);
        add("no_track_input", None);
        add("terminate_on_proc_exit", None);
        add("timed", Some(whole_seconds(limit).to_string()));
        add("terminate_after_timed", None);
        for (option, value) in OPTIONAL {
            if self.knows(option) {
                add(option, value.map(str::to_owned));
            }
        }
        if pc_latency {
            add(PC_LATENCY, None);
        }
        Ok(arguments)
    }
}

/// PresentMon takes whole seconds. A part of one counts as a second.
fn whole_seconds(limit: Duration) -> u64 {
    limit.as_secs() + u64::from(limit.subsec_nanos() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::fs;
    use std::path::PathBuf;

    /// A made-up build with these options between other data.
    fn build<'a>(options: impl IntoIterator<Item = &'a str>) -> Console {
        let mut image = b"MZ\x90 --process_id as plain text does not count ".to_vec();
        for option in options {
            image.extend(option.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
            image.push(0xCC);
        }
        Console { image, file: None }
    }

    fn arguments(console: &Console, pc_latency: bool) -> Vec<String> {
        console
            .arguments(
                4242,
                "RustCapX-1-a-0",
                Duration::from_millis(44_200),
                pc_latency,
            )
            .unwrap()
    }

    #[test]
    fn the_digest_distinguishes_builds_with_identical_options() {
        let mut console = build(REQUIRED);
        let original = console.identity();
        assert!(original.sha256.is_some());
        assert!(original.version.is_none());
        console.image.push(0);
        assert_ne!(console.identity().sha256, original.sha256);
    }

    #[test]
    fn records_one_process_in_a_session_of_its_own() {
        let optional = OPTIONAL.map(|(option, _)| option);
        let console = build(REQUIRED.into_iter().chain(optional).chain([PC_LATENCY]));
        let expected = "--process_id 4242 --output_stdout --session_name RustCapX-1-a-0 \
             --qpc_time_ms --no_track_input --terminate_on_proc_exit --timed 45 \
             --terminate_after_timed --track_frame_type --track_app_timing \
             --write_display_metadata --set_circular_buffer_size 4096";
        assert_eq!(arguments(&console, false).join(" "), expected);
        assert_eq!(
            arguments(&console, true).join(" "),
            format!("{expected} --track_pc_latency")
        );
    }

    #[test]
    fn never_touches_other_sessions_rights_or_input() {
        let optional = OPTIONAL.map(|(option, _)| option);
        let console = build(REQUIRED.into_iter().chain(optional).chain([PC_LATENCY]));
        for argument in arguments(&console, true) {
            for forbidden in [
                "existing_session",
                "admin",
                "hotkey",
                "scroll",
                "output_file",
            ] {
                assert!(!argument.contains(forbidden), "{argument}");
            }
        }
    }

    #[test]
    fn older_builds_get_only_the_options_they_know() {
        // The public 2.5.1 build knows all but this one, and would exit because of it.
        let optional = OPTIONAL.map(|(option, _)| option);
        let older = optional
            .into_iter()
            .filter(|option| *option != "write_display_metadata");
        let console = build(REQUIRED.into_iter().chain(older));
        let arguments = arguments(&console, false);
        assert!(arguments.contains(&"--track_frame_type".to_owned()));
        assert!(!arguments.contains(&"--write_display_metadata".to_owned()));
        // A missing choice of the user is an error, not a silent gap in the recording.
        let limit = Duration::from_secs(1);
        assert!(console.arguments(1, "s", limit, true).is_err());
    }

    #[test]
    fn options_only_count_as_complete_literals() {
        let console = build(["qpc_time_ms", "track_app_timing_v2"]);
        assert!(console.knows("qpc_time_ms"));
        assert!(!console.knows("qpc_time"));
        assert!(!console.knows("track_app_timing"));
        assert!(!console.knows("process_id"));
        assert!(!build([]).knows("process_id"));
    }

    #[cfg(windows)]
    #[test]
    fn the_executable_cannot_be_exchanged_before_it_is_started() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("PresentMon.exe");
        let other = folder.path().join("other.exe");
        fs::write(&path, &build(REQUIRED).image).unwrap();
        fs::write(&other, "another program").unwrap();

        let console = Console::open(&path).unwrap();
        assert!(fs::write(&path, "another program").is_err());
        assert!(fs::rename(&other, &path).is_err());
        assert!(fs::remove_file(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), console.image);
        drop(console);
        fs::write(&path, "another program").unwrap();
        let error = Console::open(&path).unwrap_err().to_string();
        assert!(error.contains("not a PresentMon 2 console"), "{error}");
    }

    #[test]
    fn the_executable_is_neither_searched_for_nor_guessed() {
        let here = std::env::current_exe().unwrap();
        for (path, reason) in [
            (PathBuf::from("PresentMon.exe"), "full path"),
            (PathBuf::new(), "full path"),
            (here.with_file_name("PresentMon.bat"), "full path"),
            (here.with_file_name("PresentMon"), "full path"),
            (
                here.with_file_name("no such PresentMon.exe"),
                "Could not read",
            ),
        ] {
            let error = Console::open(&path).unwrap_err().to_string();
            assert!(error.contains(reason), "{error}");
        }
    }
}
