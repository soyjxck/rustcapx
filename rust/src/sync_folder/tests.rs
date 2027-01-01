//! The way of a file from one computer to another. Both are temporary folders. No test needs a sync
//! program, an account or a network.

use super::*;
use crate::model::{Frame, Metadata, Run, Sample, SensorTrack, StreamId, Timing};
use crate::storage;
use serde_json::json;
use std::fs::File;
use std::process::Command;
use std::sync::Barrier;
use std::thread;
use std::time::Duration;
use tempfile::TempDir;

/// Every text of the test record. None may turn up in a summary.
const PRIVATE: &str = "PRIVATE";

/// What the second run of [`record`] gives, and all that a summary may hold.
const SUMMARY: &str = r#"{
  "format": "rustcapx-shared-summary",
  "version": 1,
  "note": "Stock settings",
  "synthetic": false,
  "frames": 1230,
  "length_s": 12,
  "generated_frames_possible": false,
  "timings": [
    {
      "timing": "present",
      "frames": 1230,
      "avg_fps": 100.0,
      "p1_fps": 71.4,
      "p01_fps": 71.4,
      "low1_fps": 71.4,
      "low01_fps": 71.4,
      "p99_ms": 14.0,
      "p999_ms": 14.0,
      "max_ms": 14.0,
      "stddev_ms": 4.0,
      "stutter_pct": 0.0
    },
    {
      "timing": "display",
      "frames": 1230,
      "avg_fps": 100.0,
      "p1_fps": 100.0,
      "p01_fps": 100.0,
      "low1_fps": 100.0,
      "low01_fps": 100.0,
      "p99_ms": 10.0,
      "p999_ms": 10.0,
      "max_ms": 10.0,
      "stddev_ms": 0.0,
      "stutter_pct": 0.0
    }
  ]
}
"#;

/// A folder to pick and one for recordings, which does not exist yet.
struct Computer {
    picked: PathBuf,
    library: PathBuf,
    _temp: TempDir,
}

impl Computer {
    fn new() -> Self {
        let temp = TempDir::new().unwrap();
        // A link can lead to the temporary folder of a system. `mklink` takes no `\\?\` paths.
        let root = fs::canonicalize(temp.path()).unwrap();
        let root = Path::new(root.to_str().unwrap().trim_start_matches(r"\\?\"));
        let (picked, library) = (root.join("picked"), root.join("library"));
        fs::create_dir(&picked).unwrap();
        Self {
            picked,
            library,
            _temp: temp,
        }
    }

    fn folder(&self) -> SyncFolder {
        SyncFolder::open(&self.picked).unwrap()
    }
}

/// Frames of 6 and 14 ms in turn that the display shows every 10 ms.
fn run(pid: u32, frames: usize) -> Run {
    let mut time_ms = 0.0;
    let frames = (0..frames).map(|index| {
        let present_ms = [6.0, 14.0][index % 2];
        time_ms += present_ms;
        Frame {
            time_s: time_ms / 1000.0,
            present_ms: Some(present_ms),
            display_ms: Some(10.0),
            frame_type: Some(PRIVATE.into()),
            present_mode: Some(PRIVATE.into()),
            ..Frame::default()
        }
    });
    let readings = [(0.25, Some(287.5)), (0.5, None)];
    Run {
        id: StreamId {
            application: PRIVATE.into(),
            pid,
            swap_chain: PRIVATE.into(),
        },
        runtime: PRIVATE.into(),
        frames: frames.collect(),
        sensors: vec![SensorTrack {
            key: PRIVATE.into(),
            name: PRIVATE.into(),
            kind: PRIVATE.into(),
            unit: PRIVATE.into(),
            samples: readings
                .map(|(time_s, value)| Sample { time_s, value })
                .into(),
        }],
        extras: Metadata::from([(PRIVATE.to_owned(), json!([PRIVATE, 4711, null]))]),
    }
}

/// A capture of two swap chains that presented at the same time.
fn record() -> Session {
    Session {
        title: PRIVATE.into(),
        comment: PRIVATE.into(),
        created: "2026-12-30T04:15:00+01:00".into(),
        cpu: PRIVATE.into(),
        gpu: PRIVATE.into(),
        runs: vec![run(1111, 20), run(4242, 1234)],
        metadata: Metadata::from([
            ("DeviceName".to_owned(), json!(PRIVATE)),
            ("capture".to_owned(), json!({"source": PRIVATE})),
        ]),
        warnings: vec![format!("Run 2: {PRIVATE}")],
    }
}

fn count(folder: &Path) -> usize {
    fs::read_dir(folder).unwrap().count()
}

fn only_item(folder: &SyncFolder) -> Item {
    let listing = folder.list().unwrap();
    assert_eq!((listing.items.len(), listing.ignored), (1, 0));
    listing.items.into_iter().next().unwrap()
}

/// Puts a file with any content into the shared folder, under the name that fits it.
fn plant(folder: &SyncFolder, kind: Kind, content: &[u8]) -> PathBuf {
    let path = folder
        .path()
        .join(kind.file_name(ContentId::of(content), folder.naming));
    fs::create_dir_all(folder.path()).unwrap();
    fs::write(&path, content).unwrap();
    path
}

/// Unlike a symbolic link, a junction needs no special right on Windows.
fn link_folder(original: &Path, link: &Path) {
    if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.args(["/C", "mklink", "/J"]).arg(link).arg(original);
        assert!(command.output().unwrap().status.success());
    } else {
        let mut command = Command::new("ln");
        command.arg("-s").arg(original).arg(link);
        assert!(command.status().unwrap().success());
    }
}

#[test]
fn choosing_a_previous_inbox_keeps_its_files_and_ids() {
    let computer = Computer::new();
    let old = computer.picked.join("RustCap-Share");
    fs::create_dir(&old).unwrap();
    let record = record();
    let summary = SUMMARY.replace("rustcapx-shared-summary", "rustcap-shared-summary");
    let summary_id = ContentId::of(summary.as_bytes());
    let archive = archive::encode(&archive::select(&record, 1).unwrap()).unwrap();
    let run_id = ContentId::of(&archive);
    let run_path = old.join(format!("rustcap-run-{run_id}.rustcap.json"));
    fs::write(
        old.join(format!("rustcap-summary-{summary_id}.json")),
        &summary,
    )
    .unwrap();
    fs::write(&run_path, &archive).unwrap();

    // Selecting the parent never opts in to a second inbox.
    assert!(computer.folder().list().unwrap().items.is_empty());
    let folder = SyncFolder::open(&old).unwrap();
    let listing = folder.list().unwrap();
    assert_eq!(listing.items.len(), 2);
    let item = listing.find(&summary_id.short()).unwrap();
    assert_eq!(folder.read_summary(item).unwrap().note, "Stock settings");
    let preview = folder
        .preview_summary(&record, 1, "Stock settings")
        .unwrap();
    assert_eq!(preview.presence(), Presence::Identical);
    let run = listing.find(&run_id.short()).unwrap();
    let import = folder.preview_import(run, &computer.library).unwrap();
    assert_eq!(fs::read(import.apply().unwrap().path).unwrap(), archive);
    assert_eq!(
        folder.preview_full_run(&record, 1).unwrap().presence(),
        Presence::Identical
    );
    fs::write(&run_path, b"changed").unwrap();
    assert!(folder.read_run(run).is_err());
    assert!(!computer.folder().path().exists());
}

#[test]
fn a_summary_holds_this_and_nothing_else() {
    let computer = Computer::new();
    let folder = computer.folder();
    assert_eq!(Kind::default(), Kind::Summary);
    let preview = folder
        .preview_summary(&record(), 1, " Stock settings ")
        .unwrap();
    assert_eq!(preview.text(), Some(SUMMARY));
    assert_eq!(preview.warning(), None);
    assert!(!preview.contents().concat().contains(PRIVATE));
    assert!(!preview.path().to_str().unwrap().contains(PRIVATE));
    assert_eq!(count(&computer.picked), 0, "a preview writes nothing");

    assert!(preview.apply(false).unwrap().created);
    let item = only_item(&folder);
    assert_eq!((item.id, item.kind), (preview.id(), Kind::Summary));
    assert_eq!(item.bytes, preview.size() as u64);
    let summary = folder.read_summary(&item).unwrap();
    assert_eq!(summary.note, "Stock settings");
    assert_eq!(summary.timings[1].timing, Timing::Display);
    assert!(folder.preview_import(&item, &computer.library).is_err());
    assert!(folder.read_run(&item).is_err());
    assert!(folder.preview_summary(&record(), 2, "").is_err());
}

#[test]
fn a_full_run_comes_back_as_it_was() {
    let (first, second) = (Computer::new(), Computer::new());
    let (folder, record) = (first.folder(), record());
    let preview = folder.preview_full_run(&record, 1).unwrap();
    assert_eq!(preview.warning(), Some(FULL_RUN_WARNING));
    assert_eq!(preview.text(), None);
    assert!(preview.apply(false).is_err());
    assert_eq!(count(&first.picked), 0, "without a yes nothing is written");
    let shared = preview.apply(true).unwrap();
    assert!(shared.created);

    // The sync program.
    let other = second.folder();
    fs::create_dir(other.path()).unwrap();
    fs::copy(
        &shared.path,
        other.path().join(shared.path.file_name().unwrap()),
    )
    .unwrap();

    let item = only_item(&other);
    assert!(other.read_summary(&item).is_err());
    let import = other.preview_import(&item, &second.library).unwrap();
    assert_eq!(other.read_run(&item).unwrap(), *import.session());
    assert_eq!(
        (import.id(), import.presence()),
        (preview.id(), Presence::Missing)
    );
    assert_eq!(import.contents(), preview.contents());
    assert!(!second.library.exists(), "a preview writes nothing");
    let imported = import.apply().unwrap();
    assert!(imported.created);
    assert_eq!(imported.path.parent(), Some(second.library.as_path()));
    assert!(!imported.path.to_str().unwrap().contains(PRIVATE));
    let recordings = storage::list(&second.library).unwrap();
    assert_eq!(recordings, [imported.path.as_path()]);

    let opened = storage::open(&imported.path).unwrap();
    assert_eq!(opened, *import.session());
    assert_eq!(opened.runs, record.runs[1..]);
    assert_eq!(opened.created, record.created);
    assert_eq!(opened.warnings, [PRIVATE]);
    // The other computer shares the same file, not another version of it.
    let again = other.preview_full_run(&opened, 0).unwrap();
    assert_eq!(
        (again.id(), again.presence()),
        (preview.id(), Presence::Identical)
    );
}

#[test]
fn a_record_with_one_run_keeps_everything() {
    let computer = Computer::new();
    let folder = computer.folder();
    let mut record = record();
    record.runs.remove(0);
    folder
        .preview_full_run(&record, 0)
        .unwrap()
        .apply(true)
        .unwrap();
    let import = folder
        .preview_import(&only_item(&folder), &computer.library)
        .unwrap();
    assert_eq!(*import.session(), record);
}

#[test]
fn a_second_time_changes_nothing() {
    let computer = Computer::new();
    let (folder, record) = (computer.folder(), record());
    let full = folder.preview_full_run(&record, 1).unwrap();
    let summary = folder.preview_summary(&record, 1, "").unwrap();
    for created in [true, false] {
        assert_eq!(full.apply(true).unwrap().created, created);
        assert_eq!(summary.apply(false).unwrap().created, created);
    }
    assert_eq!(count(folder.path()), 2);
    let same = folder.preview_summary(&record, 1, "").unwrap();
    assert_eq!(same.presence(), Presence::Identical);
    let noted = folder.preview_summary(&record, 1, "Undervolted").unwrap();
    assert_eq!(noted.presence(), Presence::Missing);

    let listing = folder.list().unwrap();
    let item = listing.find(&full.id().short()).unwrap();
    for created in [true, false] {
        let import = folder.preview_import(item, &computer.library).unwrap();
        assert_eq!(import.apply().unwrap().created, created);
    }
    assert_eq!(count(&computer.library), 1);
    assert!(listing.find("").is_err());
    assert!(listing.find("00000000").is_err());
}

#[test]
fn one_of_several_programs_creates_the_file() {
    let computer = Computer::new();
    let preview = computer.folder().preview_full_run(&record(), 1).unwrap();
    let start = Barrier::new(8);
    let results: Vec<Applied> = thread::scope(|scope| {
        let share = || {
            start.wait();
            preview.apply(true).unwrap()
        };
        let threads: Vec<_> = (0..8).map(|_| scope.spawn(share)).collect();
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect()
    });
    assert_eq!(results.iter().filter(|result| result.created).count(), 1);
    assert_eq!(count(preview.path().parent().unwrap()), 1);
}

#[test]
fn a_changed_file_is_neither_used_nor_replaced() {
    let computer = Computer::new();
    let (folder, record) = (computer.folder(), record());
    let full = folder.preview_full_run(&record, 0).unwrap();
    let path = full.apply(true).unwrap().path;
    let mut content = fs::read(&path).unwrap();
    content.push(b' ');
    fs::write(&path, &content).unwrap();

    let item = only_item(&folder);
    for error in [
        folder.read_run(&item).unwrap_err(),
        folder.preview_import(&item, &computer.library).unwrap_err(),
    ] {
        assert!(format!("{error:#}").contains("does not fit its name"));
    }
    let error = full.apply(true).unwrap_err().to_string();
    assert!(error.contains("replaces no file"), "{error}");
    assert!(folder.preview_full_run(&record, 0).is_err());
    assert_eq!(fs::read(&path).unwrap(), content);
    assert!(!computer.library.exists());

    // The same goes for a local recording that has the name of an import.
    fs::remove_file(&path).unwrap();
    full.apply(true).unwrap();
    let import = folder
        .preview_import(&only_item(&folder), &computer.library)
        .unwrap();
    fs::create_dir(&computer.library).unwrap();
    fs::write(import.path(), "mine").unwrap();
    assert!(import.apply().is_err());
    assert_eq!(fs::read(import.path()).unwrap(), b"mine");
}

#[test]
fn a_file_that_fits_its_name_can_still_be_wrong() {
    let computer = Computer::new();
    let folder = computer.folder();
    for (kind, content) in [
        (Kind::Summary, "{}"),
        (Kind::FullRun, "{}"),
        (Kind::FullRun, r#"{"Hash":"1","Info":{},"Runs":[{}]}"#),
        (Kind::FullRun, SUMMARY),
    ] {
        let path = plant(&folder, kind, content.as_bytes());
        let item = only_item(&folder);
        assert_eq!((item.kind, item.state), (kind, State::Local));
        let error = match kind {
            Kind::Summary => folder.read_summary(&item).unwrap_err(),
            Kind::FullRun => folder.preview_import(&item, &computer.library).unwrap_err(),
        };
        assert!(error.to_string().ends_with("cannot be used"), "{error}");
        fs::remove_file(path).unwrap();
    }
    assert!(!computer.library.exists());
}

#[test]
fn a_listing_takes_only_own_files_of_a_possible_size() {
    let computer = Computer::new();
    let folder = computer.folder();
    let empty = folder.list().unwrap();
    assert!(empty.items.is_empty() && !folder.path().exists());

    let oldest = plant(&folder, Kind::Summary, b"oldest");
    let newest = plant(&folder, Kind::FullRun, b"newest");
    let nothing = plant(&folder, Kind::FullRun, b"");
    let large = plant(&folder, Kind::Summary, b"large");
    File::options()
        .write(true)
        .open(&large)
        .unwrap()
        .set_len(MAX_SUMMARY_BYTES + 1)
        .unwrap();
    for (path, day) in [(&oldest, 1), (&nothing, 2), (&large, 3), (&newest, 4)] {
        let file = File::options().write(true).open(path).unwrap();
        let time = UNIX_EPOCH + Duration::from_secs(day * 86_400);
        file.set_modified(time).unwrap();
    }
    fs::write(folder.path().join("PRIVATE notes.txt"), "text").unwrap();
    let id = ContentId::of(b"folder");
    fs::create_dir(
        folder
            .path()
            .join(Kind::FullRun.file_name(id, folder.naming)),
    )
    .unwrap();

    let listing = folder.list().unwrap();
    let found: Vec<_> = listing
        .items
        .iter()
        .map(|item| (item.id, item.state))
        .collect();
    assert_eq!(
        found,
        [
            (ContentId::of(b"newest"), State::Local),
            (ContentId::of(b"large"), State::WrongSize),
            (ContentId::of(b""), State::WrongSize),
            (ContentId::of(b"oldest"), State::Local),
        ]
    );
    assert_eq!(listing.ignored, 2);
    assert!(folder.read_summary(&listing.items[1]).is_err());
    let text = serde_json::to_string(&listing).unwrap();
    assert!(
        text.contains("\"modified\":\"1970-01-05T00:00:00Z\""),
        "{text}"
    );
    assert!(!text.contains(PRIVATE), "{text}");

    assert!(folder.list_up_to(6).is_ok());
    assert!(folder.list_up_to(5).is_err());
}

#[test]
fn only_a_plain_local_folder_can_be_picked() {
    let computer = Computer::new();
    let file = computer.picked.join("file");
    fs::write(&file, "text").unwrap();
    assert!(SyncFolder::open(&file).is_err());
    assert!(SyncFolder::open(&computer.picked.join("missing")).is_err());
    assert!(SyncFolder::open(Path::new("")).is_err());

    // The next computer may see the shared folder first.
    let folder = computer.folder();
    fs::create_dir(folder.path()).unwrap();
    let same = SyncFolder::open(folder.path()).unwrap();
    assert_eq!(same.path(), folder.path());

    let blocked = Computer::new();
    fs::write(blocked.picked.join(FOLDER_NAME), "text").unwrap();
    assert!(SyncFolder::open(&blocked.picked).is_err());
}

#[test]
fn no_link_is_followed() {
    let computer = Computer::new();
    let folder = computer.folder();
    let preview = folder.preview_full_run(&record(), 1).unwrap();
    let elsewhere = Computer::new();
    let link = elsewhere.picked.join("link");
    link_folder(&computer.picked, &link);
    for path in [&link, &link.join(".."), &link.join("inside")] {
        // Windows resolves `..` before it looks at the link.
        if cfg!(windows) && path.ends_with("..") {
            continue;
        }
        assert!(SyncFolder::open(path).is_err(), "{}", path.display());
    }
    let error = SyncFolder::open(&link).unwrap_err().to_string();
    assert!(error.contains("is a link"), "{error}");

    // The shared folder is replaced by a link after it was picked.
    let target = elsewhere.picked.join("target");
    fs::create_dir(&target).unwrap();
    link_folder(&target, folder.path());
    assert!(folder.list().is_err());
    assert!(preview.apply(true).is_err());
    assert!(folder.preview_full_run(&record(), 1).is_err());
    assert_eq!(count(&target), 0);
}

#[test]
fn a_link_to_a_file_is_not_listed() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink as symlink_file;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file;

    let computer = Computer::new();
    let folder = computer.folder();
    let preview = folder.preview_full_run(&record(), 1).unwrap();
    let path = preview.apply(true).unwrap().path;
    let original = computer.picked.join("original");
    let item = only_item(&folder);
    fs::rename(&path, &original).unwrap();
    if let Err(error) = symlink_file(&original, &path) {
        eprintln!("skipped, this account cannot create links: {error}");
        return;
    }
    let listing = folder.list().unwrap();
    assert_eq!((listing.items.len(), listing.ignored), (0, 1));
    // The content behind the link is right, and the item was listed before it became one.
    assert!(folder.preview_import(&item, &computer.library).is_err());
    assert!(preview.apply(true).is_err());
}

#[test]
fn an_import_stays_out_of_the_shared_folder() {
    let computer = Computer::new();
    let folder = computer.folder();
    let preview = folder.preview_full_run(&record(), 1).unwrap();
    preview.apply(true).unwrap();
    let item = only_item(&folder);
    let nested = folder.path().join("Recordings");
    for library in [folder.path(), nested.as_path()] {
        let error = folder.preview_import(&item, library).unwrap_err();
        assert!(error.to_string().contains("inside the shared one"));
    }
    // The folder around it is as good as any other.
    let import = folder.preview_import(&item, &computer.picked).unwrap();
    assert!(import.apply().unwrap().created);
}

/// Windows keeps the attribute that marks such a file on ordinary files as well.
#[cfg(windows)]
#[test]
fn a_file_that_is_only_online_is_never_opened() {
    use std::io::Write;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_OFFLINE;

    let computer = Computer::new();
    let folder = computer.folder();
    let preview = folder.preview_full_run(&record(), 1).unwrap();
    let content = fs::read(preview.apply(true).unwrap().path).unwrap();
    let local = only_item(&folder);
    fs::remove_file(preview.path()).unwrap();
    // Nobody else may open the file while the test has it, so an attempt would show.
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .attributes(FILE_ATTRIBUTE_OFFLINE)
        .open(preview.path())
        .unwrap();
    file.write_all(&content).unwrap();
    drop(file);
    let _guard = File::options()
        .read(true)
        .share_mode(0)
        .open(preview.path())
        .unwrap();

    let item = only_item(&folder);
    assert_eq!(item.state, State::OnlineOnly);
    // Also if the file was still on the computer when it was listed.
    for item in [&item, &local] {
        let error = folder.preview_import(item, &computer.library).unwrap_err();
        assert!(
            format!("{error:#}").contains("downloads nothing"),
            "{error:#}"
        );
    }
    let again = folder.preview_full_run(&record(), 1).unwrap();
    assert_eq!(again.presence(), Presence::OnlineOnly);
    assert!(
        again
            .apply(true)
            .unwrap_err()
            .to_string()
            .contains("online")
    );
    assert!(!computer.library.exists());
}
