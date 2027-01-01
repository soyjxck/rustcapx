//! Shares runs between computers through a folder the user picks.
//!
//! OneDrive, Syncthing or another program may copy that folder to other computers. This module only
//! sees a folder on a local drive. It opens no connection, knows no account and starts no program.
//! Nothing happens by itself either: there is no watcher and no timer, and it never searches for
//! such a folder. Every call does one thing and returns when that is done, so a window should call
//! it on a worker thread.
//!
//! # Files
//!
//! Use [`FOLDER_NAME`] inside the selected folder, or select an inbox itself. Choosing an existing
//! `RustCap-Share` directly keeps its previous filenames and summary format for older clients.
//! Never search for another inbox alongside the selected one.
//! There are two [kinds](Kind):
//!
//! - A **summary** is the one to offer first. It has rounded frame time statistics and a note that
//!   was typed for it, see [`SharedSummary`]. Nothing else of the record gets into it: no name,
//!   title, comment, date, hardware, sensor, ID or path, and not the frames.
//! - A **full run** is one run without any loss, as a record of its own in the format of
//!   [`storage::save_archive`](crate::storage::save_archive). Only this kind can be imported. It
//!   tells everything the record knows about a person and a computer, so it takes a choice of its
//!   own and a yes to [`FULL_RUN_WARNING`].
//!
//! A file is named after its kind and the SHA-256 of its content, see [`ContentId`]. The same run
//! gives the same file on every computer. To share or import it again changes nothing.
//!
//! # Preview, then apply
//!
//! [`SyncFolder::preview_summary`], [`SyncFolder::preview_full_run`] and
//! [`SyncFolder::preview_import`] write nothing. A preview holds the very bytes that its `apply`
//! writes, and tells whether they are there already. `apply` creates that file and a missing folder
//! for it. No file that exists is ever replaced, renamed or deleted, so old ones stay until the
//! user removes them. [`SyncFolder::read_summary`] and [`SyncFolder::read_run`] only read.
//!
//! # Files from others
//!
//! Whoever can write to the folder can put anything there. Therefore
//!
//! - only files with a name of the form above are listed. All other entries are counted, and their
//!   names are not passed on.
//! - listing opens no file. One is read when the caller asks for it, up to a fixed size, and has to
//!   fit its ID. A changed, damaged or incomplete file does not. That is **no signature**: it does
//!   not tell who wrote a file.
//! - what a full run takes in memory is limited before any of it is built.
//! - an imported copy gets a name of this program and nothing of a name in the file.
//! - links are refused, from the drive down to the shared file. On Windows these are symbolic
//!   links, junctions, mounted folders and all other reparse points except those of the Cloud Files
//!   API. OneDrive uses these for its own folders and files, which stay where they are.
//! - a file whose content is online is listed as [`State::OnlineOnly`] and never opened, because
//!   that would download it.
//!
//! # What nobody can promise
//!
//! - A shared file cannot be taken back. Other computers and the sync program may keep copies, and
//!   the time of a file tells when it was shared.
//! - Only Windows tells which files are online, and only if the sync program says so. A virtual
//!   drive that does not can download a file when the caller reads it.
//! - Network drives are refused on Windows. Other systems do not tell them from local ones.
//!
//! # Example
//!
//! ```no_run
//! use rustcapx::{storage, sync_folder::SyncFolder};
//! use std::path::Path;
//!
//! let folder = SyncFolder::open(Path::new(r"D:\Sync"))?;
//! let session = storage::open(Path::new("capture.json"))?;
//! let preview = folder.preview_summary(&session, 0, "Stock settings")?;
//! println!("{}", preview.contents().join("\n"));
//! // After the user agreed. The answer only matters for a full run, which has a warning.
//! preview.apply(false)?;
//!
//! let listing = folder.list()?;
//! let preview = folder.preview_import(listing.find("3fa9c1d2")?, Path::new(r"D:\Recordings"))?;
//! println!("{}", preview.contents().join("\n"));
//! let imported = storage::open(&preview.apply()?.path)?;
//! println!("{} frames", imported.runs[0].frames.len());
//! # Ok::<(), anyhow::Error>(())
//! ```

use crate::model::Session;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Serialize, Serializer};
use std::cmp::Reverse;
use std::fs::{self, DirEntry, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

mod archive;
mod content;
mod guard;
mod summary;
#[cfg(test)]
mod tests;

pub use content::ContentId;
pub use summary::{SharedSummary, SharedTiming};

/// The folder for shared files. The desktop can create it empty during setup.
pub const FOLDER_NAME: &str = "RustCapX-Share";
const PREVIOUS_FOLDER: &str = "RustCap-Share";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Naming {
    Current,
    Previous,
}

/// The largest full run. Half an hour at 240 FPS takes about 160 MiB.
pub const MAX_RUN_BYTES: u64 = 256 * 1024 * 1024;
/// The largest summary. A real one has about 1 KiB.
pub const MAX_SUMMARY_BYTES: u64 = 64 * 1024;
/// The most entries the shared folder may have.
pub const MAX_ENTRIES: usize = 5000;
/// The longest note of a summary.
pub const MAX_NOTE_CHARS: usize = 80;

/// What to show before a full run is shared. [`ExportPreview::apply`] asks for the answer.
pub const FULL_RUN_WARNING: &str = "This file holds the whole recording: the program with its \
    process ID, title and comment, date and time, hardware, the name of the computer if the \
    record has it, every frame and every sensor. Everyone who can open the shared folder can read \
    and copy it, and RustCapX cannot take it back. Share a summary instead unless you trust all \
    of them with that.";

/// Why a file is not opened, and what helps.
const ONLINE_ONLY: &str = "The sync program keeps this online, and RustCapX downloads nothing. \
    Tell it to keep the selected folder on this computer (in Explorer: Always keep on this \
    device), then list the files again.";

/// What an import adds to the description of a file that this version would write differently.
const OTHER_VERSION: &str = "Another version of RustCapX wrote this file. The copy keeps all of \
    it, but this version may not show all of it, and leaves that out when it saves the run again";

/// The least digits of an ID that [`Listing::find`] takes.
pub(crate) const MIN_DIGITS: usize = 8;
/// The longest line of a description.
const MAX_LINE_CHARS: usize = 160;

/// What a shared file holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A [`SharedSummary`].
    #[default]
    Summary,
    /// One run with everything its record knows.
    FullRun,
}

/// Whether a listed file can be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// It is on this computer. Its content is checked when it is read, and not before.
    Local,
    /// The sync program keeps its content online. To read it would download it, so that is refused.
    OnlineOnly,
    /// It is empty or larger than RustCapX writes one.
    WrongSize,
}

impl State {
    /// What to tell the user about a file that cannot be read.
    pub fn problem(self) -> Option<&'static str> {
        match self {
            Self::Local => None,
            Self::OnlineOnly => Some(ONLINE_ONLY),
            Self::WrongSize => Some("RustCapX writes no file of this size, so it is not read."),
        }
    }
}

/// A shared file as [`SyncFolder::list`] sees it from outside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub id: ContentId,
    pub kind: Kind,
    pub state: State,
    pub bytes: u64,
    /// When the file changed, as far as the file system of this computer tells. Always a date that
    /// `chrono` can show.
    #[serde(serialize_with = "as_text")]
    pub modified: Option<SystemTime>,
}

fn as_text<S: Serializer>(time: &Option<SystemTime>, serializer: S) -> Result<S::Ok, S::Error> {
    let time = time.map(DateTime::<Utc>::from);
    let text = time.map(|time| time.to_rfc3339_opts(SecondsFormat::Secs, true));
    text.serialize(serializer)
}

/// What is in the shared folder.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Listing {
    /// The latest file comes first.
    pub items: Vec<Item>,
    /// How many entries are left out: links, folders and files with other names.
    pub ignored: usize,
}

impl Listing {
    /// The file whose ID starts with these digits, for a command line. [`ContentId::short`] has
    /// enough of them.
    pub fn find(&self, digits: &str) -> Result<&Item> {
        ensure!(
            digits.len() >= MIN_DIGITS,
            "Give at least {MIN_DIGITS} digits of the ID"
        );
        let digits = digits.to_ascii_lowercase();
        let fits = |item: &&Item| item.id.to_string().starts_with(&digits);
        let mut found = self.items.iter().filter(fits);
        match (found.next(), found.next()) {
            (Some(item), None) => Ok(item),
            (None, _) => bail!("No shared file has an ID that starts with {digits}"),
            (Some(_), Some(_)) => bail!("The IDs of several shared files start with {digits}"),
        }
    }
}

/// What has the name of a file that a preview would create.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Presence {
    /// Nothing. `apply` creates the file.
    Missing,
    /// The same file. `apply` changes nothing.
    Identical,
    /// A file that is only online. `apply` fails because its bytes cannot be compared.
    OnlineOnly,
}

/// What `apply` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Applied {
    pub path: PathBuf,
    /// False if the file was there already.
    pub created: bool,
}

/// The place for shared files in a folder the user picked.
#[derive(Debug, Clone)]
pub struct SyncFolder {
    picked: PathBuf,
    /// The selected inbox, or [`FOLDER_NAME`] inside the chosen parent.
    path: PathBuf,
    naming: Naming,
}

impl SyncFolder {
    /// Takes the folder the user picked. It has to exist on a drive of this computer, and no link
    /// may lead to it. Nothing is created or listed.
    ///
    /// On the next computer somebody may pick the shared folder itself, which its name tells.
    pub fn open(picked: &Path) -> Result<Self> {
        let picked = std::path::absolute(picked).context("Pick a folder to share runs in")?;
        let path = Self::destination(&picked);
        let naming = if path
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(PREVIOUS_FOLDER))
        {
            Naming::Previous
        } else {
            Naming::Current
        };
        let folder = Self {
            picked,
            path,
            naming,
        };
        folder.exists()?;
        Ok(folder)
    }

    /// Show the destination before the user authorizes a local folder check.
    /// This is a path calculation only. Every operation still goes through `open`.
    pub(crate) fn destination(picked: &Path) -> PathBuf {
        if picked.file_name().is_some_and(|name| {
            name.eq_ignore_ascii_case(FOLDER_NAME) || name.eq_ignore_ascii_case(PREVIOUS_FOLDER)
        }) {
            picked.to_owned()
        } else {
            picked.join(FOLDER_NAME)
        }
    }

    /// Where the shared files are. The folder may not exist yet.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Lists the shared files by name, size and date. None is opened, and a folder that does not
    /// exist yet is an empty one.
    pub fn list(&self) -> Result<Listing> {
        self.list_up_to(MAX_ENTRIES)
            .with_context(|| format!("Could not list {}", self.path.display()))
    }

    fn list_up_to(&self, max_entries: usize) -> Result<Listing> {
        let mut listing = Listing::default();
        if !self.exists()? {
            return Ok(listing);
        }
        for (index, entry) in fs::read_dir(&self.path)?.enumerate() {
            ensure!(
                index < max_entries,
                "it has more than {max_entries} entries. Move old files to another folder"
            );
            match item(&entry?, self.naming) {
                Some(item) => listing.items.push(item),
                None => listing.ignored += 1,
            }
        }
        listing
            .items
            .sort_by_key(|item| Reverse((item.modified, item.id)));
        Ok(listing)
    }

    /// Reads the results in a summary. There is nothing to import, because it has no frames.
    pub fn read_summary(&self, item: &Item) -> Result<SharedSummary> {
        ensure!(
            item.kind == Kind::Summary,
            "This is a full run, which can be imported"
        );
        SharedSummary::from_bytes(&self.read(item)?).with_context(|| unusable(item))
    }

    /// Prepares the summary of one run, counted from 0. This is what to offer by default.
    ///
    /// The note is empty or something a person typed for this file. Never fill in a title, a file
    /// name or another text of the record: it would be shared with the summary.
    pub fn preview_summary(
        &self,
        session: &Session,
        run: usize,
        note: &str,
    ) -> Result<ExportPreview> {
        let chosen = session.runs.get(run);
        let chosen = chosen.with_context(|| format!("The record has no run {}", run + 1))?;
        let summary = SharedSummary::of(chosen, note, self.naming)?;
        let mut contents = summary.lines();
        contents.push(summary::LEFT_OUT.to_owned());
        self.preview(Kind::Summary, summary.to_bytes()?, contents)
    }

    /// Prepares one run, counted from 0, with everything the record says about it. Only offer this
    /// if the user asks for it, together with [`ExportPreview::warning`].
    pub fn preview_full_run(&self, session: &Session, run: usize) -> Result<ExportPreview> {
        let record = archive::select(session, run)?;
        let bytes = archive::encode(&record)?;
        self.preview(Kind::FullRun, bytes, archive::describe(&record))
    }

    fn preview(&self, kind: Kind, bytes: Vec<u8>, contents: Vec<String>) -> Result<ExportPreview> {
        let id = ContentId::of(&bytes);
        let path = self.path.join(kind.file_name(id, self.naming));
        let presence = if self.exists()? {
            guard::presence(&path, &bytes)?
        } else {
            Presence::Missing
        };
        Ok(ExportPreview {
            folder: self.clone(),
            id,
            kind,
            path,
            presence,
            contents,
            bytes,
        })
    }

    /// Reads and checks a full run, to open it without a local copy.
    ///
    /// The session lacks what another version of RustCapX wrote and this one does not know. An
    /// [import](Self::preview_import) copies the file with all of it.
    pub fn read_run(&self, item: &Item) -> Result<Session> {
        let (_, session) = self.checked_run(item)?;
        Ok(session)
    }

    /// Keep the exact bytes that were validated, including fields written by
    /// a newer version. The caller chooses a new local file outside the inbox.
    pub fn copy_run_to(&self, item: &Item, output: &Path) -> Result<Session> {
        let path = std::path::absolute(output)?;
        let parent = path
            .parent()
            .context("Choose a file for the local archive")?;
        ensure!(
            !guard::is_inside(parent, &self.path),
            "Choose a destination outside the shared inbox"
        );
        let (bytes, session) = self.checked_run(item)?;
        crate::storage::write_new(&path, &bytes)?;
        Ok(session)
    }

    fn checked_run(&self, item: &Item) -> Result<(Vec<u8>, Session)> {
        ensure!(
            item.kind == Kind::FullRun,
            "This is a summary, which has no frames to open or import"
        );
        let bytes = self.read(item)?;
        let session = archive::decode(&bytes).with_context(|| unusable(item))?;
        Ok((bytes, session))
    }

    /// Reads and checks a full run that is to be copied to the folder with the local recordings.
    ///
    /// That folder may not exist yet. It is the user's own place, so a link may lead to it.
    pub fn preview_import(&self, item: &Item, library: &Path) -> Result<ImportPreview> {
        let library = std::path::absolute(library).context("Pick a folder for recordings")?;
        ensure!(
            !guard::is_inside(&library, &self.path),
            "The recordings folder is inside the shared one. Pick another one to import runs"
        );
        let (bytes, session) = self.checked_run(item)?;
        let mut contents = archive::describe(&session);
        if !archive::is_exact(&session, &bytes) {
            contents.push(OTHER_VERSION.to_owned());
        }
        let path = library.join(format!("RustCapX-shared-{}.rustcapx.json", item.id.short()));
        let presence = guard::presence(&path, &bytes)?;
        Ok(ImportPreview {
            id: item.id,
            library,
            path,
            presence,
            contents,
            session,
            bytes,
        })
    }

    /// Reads a listed file. Its path is made from the ID again and not taken from the folder.
    fn read(&self, item: &Item) -> Result<Vec<u8>> {
        let read = || {
            if let Some(problem) = item.state.problem() {
                bail!(problem);
            }
            ensure!(self.exists()?, "the shared folder is gone");
            let path = self.path.join(item.kind.file_name(item.id, self.naming));
            guard::read(&path, item.id, item.kind.max_bytes())
        };
        read().with_context(|| format!("Could not read the shared file {}", item.id.short()))
    }

    /// Whether the shared folder exists. Looks at the whole way to it each time, because another
    /// program can have changed it in between.
    pub(crate) fn exists(&self) -> Result<bool> {
        guard::ensure_local(&self.picked)?;
        if guard::is_free(&self.path)? {
            return Ok(false);
        }
        let metadata = guard::ensure_folder(&self.path)?;
        ensure!(!guard::is_online_only(&metadata), ONLINE_ONLY);
        Ok(true)
    }

    /// Explicit setup or the first approved export. Only the dedicated
    /// directory may be created, never a missing provider root.
    pub(crate) fn create(&self) -> Result<()> {
        if self.exists()? {
            return Ok(());
        }
        match fs::create_dir(&self.path) {
            // Another program was faster.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            result => {
                result.with_context(|| format!("Could not create {}", self.path.display()))?
            }
        }
        ensure!(self.exists()?, "{} is gone again", self.path.display());
        Ok(())
    }
}

/// A file that is ready to be shared.
#[derive(Debug, Clone)]
pub struct ExportPreview {
    folder: SyncFolder,
    id: ContentId,
    kind: Kind,
    path: PathBuf,
    presence: Presence,
    contents: Vec<String>,
    bytes: Vec<u8>,
}

impl ExportPreview {
    pub fn id(&self) -> ContentId {
        self.id
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The file that `apply` creates.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    /// What had the name of the file when the preview was made.
    pub fn presence(&self) -> Presence {
        self.presence
    }

    /// What others will learn, one point per line.
    pub fn contents(&self) -> &[String] {
        &self.contents
    }

    /// The whole text of a summary. That of a full run is too long to look at.
    pub fn text(&self) -> Option<&str> {
        match self.kind {
            Kind::Summary => std::str::from_utf8(&self.bytes).ok(),
            Kind::FullRun => None,
        }
    }

    /// What the user has to accept first. `None` for a summary.
    pub fn warning(&self) -> Option<&'static str> {
        (self.kind == Kind::FullRun).then_some(FULL_RUN_WARNING)
    }

    /// Creates the file in the shared folder, from where a sync program may copy it.
    ///
    /// Fails for a full run unless the user accepted its [warning](Self::warning) for this file.
    /// For a summary the answer does not matter. After an error it can be called again.
    pub fn apply(&self, warning_accepted: bool) -> Result<Applied> {
        ensure!(
            self.warning().is_none() || warning_accepted,
            "The run is not shared, because its warning was not accepted"
        );
        self.folder.create()?;
        let result = guard::create(&self.path, &self.bytes);
        if self.kind == Kind::FullRun {
            result.map_err(|error| anyhow::anyhow!(
                "{error:#}. Check the shared folder and its sync history. A failed write can still leave a temporary copy containing private data."
            ))
        } else {
            result
        }
    }
}

/// A full run that was read, checked and is ready to be copied to the local recordings.
#[derive(Debug, Clone)]
pub struct ImportPreview {
    id: ContentId,
    library: PathBuf,
    path: PathBuf,
    presence: Presence,
    contents: Vec<String>,
    session: Session,
    bytes: Vec<u8>,
}

impl ImportPreview {
    pub fn id(&self) -> ContentId {
        self.id
    }

    /// The local recording that `apply` creates.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What had the name of the recording when the preview was made.
    pub fn presence(&self) -> Presence {
        self.presence
    }

    /// What is in the file, one point per line. The texts come from the other computer, shortened
    /// and without characters that could hide something.
    pub fn contents(&self) -> &[String] {
        &self.contents
    }

    /// The record with its one run, for a look at the results before it is imported. Its texts are
    /// as the other computer wrote them.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Takes the checked record without cloning its frame or sensor buffers.
    pub fn into_session(self) -> Session {
        self.session
    }

    /// Creates the local recording, a copy of the shared file to the byte. The shared file stays.
    pub fn apply(&self) -> Result<Applied> {
        fs::create_dir_all(&self.library)
            .with_context(|| format!("Could not create {}", self.library.display()))?;
        guard::create(&self.path, &self.bytes)
    }
}

/// Limit and sanitize free text from a received archive before showing it in a terminal.
pub(crate) fn describe_run(session: &Session) -> Vec<String> {
    archive::describe(session)
}

/// An entry with a name of this module. `None` for all others, which nobody looks at any further.
fn item(entry: &DirEntry, naming: Naming) -> Option<Item> {
    let (kind, id) = content::parse_name(&entry.file_name(), naming)?;
    // These are the properties of the entry itself. A link is no file, whatever it leads to.
    let metadata = entry.metadata().ok().filter(Metadata::is_file)?;
    let bytes = metadata.len();
    let state = if guard::is_online_only(&metadata) {
        State::OnlineOnly
    } else if (1..=kind.max_bytes()).contains(&bytes) {
        State::Local
    } else {
        State::WrongSize
    };
    Some(Item {
        id,
        kind,
        state,
        bytes,
        modified: metadata.modified().ok().filter(is_date),
    })
}

/// Whether a time lies between 1970 and the year 9999. A sync program copies the time of a file
/// from the other computer, where it can be any number.
fn is_date(time: &SystemTime) -> bool {
    const YEAR_10000: u64 = 253_402_300_800;
    let age = time.duration_since(UNIX_EPOCH);
    age.is_ok_and(|age| age.as_secs() < YEAR_10000)
}

fn unusable(item: &Item) -> String {
    format!("The shared file {} cannot be used", item.id.short())
}

/// A text of a record on one line, shortened and without characters that hide or reorder others.
fn one_line(text: &str) -> String {
    let visible = text.chars().filter(|&character| !is_hidden(character));
    let spaced = visible.map(|character| {
        if character.is_control() || character.is_whitespace() {
            ' '
        } else {
            character
        }
    });
    let mut line: String = spaced.take(MAX_LINE_CHARS + 1).collect();
    if line.chars().count() > MAX_LINE_CHARS {
        line.pop();
        line.push('…');
    }
    line.trim().to_owned()
}

fn is_hidden(character: char) -> bool {
    matches!(
        character,
        '\u{ad}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}'
    )
}
