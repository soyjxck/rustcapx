//! The way to a file: which folders can be used, and how a file is opened and created.
//!
//! The content of a shared file is checked after it was read. This is about what comes before that.
//! A link could lead out of the folder the user picked, and opening a file that a sync program
//! keeps online would download it. Both are refused while nothing is open yet.
//!
//! Features of windows-sys 0.61.2: `Win32_Foundation`, `Win32_Storage_FileSystem`.

use super::{Applied, ContentId, ONLINE_ONLY, Presence};
use crate::storage;
use anyhow::{Context, Result, ensure};
use std::fs::{self, File, Metadata};
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

pub(super) use system::is_online_only;

/// Refuses a folder that is missing, that a link leads to or that is not on a drive of this
/// computer. The path has to be absolute.
pub(super) fn ensure_local(folder: &Path) -> Result<()> {
    system::ensure_local_drive(folder)
        .with_context(|| format!("{} cannot be used", folder.display()))?;
    let mut parts: Vec<&Path> = folder.ancestors().collect();
    parts.reverse();
    for part in parts {
        ensure_folder(part)?;
    }
    Ok(())
}

/// The properties of a folder. Fails for a link and for everything else that is no folder.
pub(super) fn ensure_folder(path: &Path) -> Result<Metadata> {
    let metadata = own_metadata(path)?;
    ensure!(metadata.is_dir(), "{} is not a folder", path.display());
    Ok(metadata)
}

/// Whether nothing has this path, not even a link that leads nowhere.
pub(super) fn is_free(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error).with_context(|| format!("Could not check {}", path.display())),
    }
}

/// Whether a folder is `outer` or lies in it, also if it does not exist yet.
pub(super) fn is_inside(folder: &Path, outer: &Path) -> bool {
    let mut parts = folder.ancestors();
    let existing = parts.find_map(|part| fs::canonicalize(part).ok());
    let outer = fs::canonicalize(outer).ok();
    existing
        .zip(outer)
        .is_some_and(|(existing, outer)| existing.starts_with(outer))
}

/// Reads a file whose SHA-256 is known.
pub(super) fn read(path: &Path, id: ContentId, max_bytes: u64) -> Result<Vec<u8>> {
    let mut content = Vec::new();
    open(path)?.take(max_bytes + 1).read_to_end(&mut content)?;
    ensure!(
        content.len() as u64 <= max_bytes,
        "it is larger than {max_bytes} bytes"
    );
    ensure!(
        ContentId::of(&content) == id,
        "its content does not fit its name. It was changed or damaged, or it is not complete yet"
    );
    Ok(content)
}

/// Whether a file with this content has the path already. Fails if it has another content.
pub(super) fn presence(path: &Path, content: &[u8]) -> Result<Presence> {
    if is_free(path)? {
        return Ok(Presence::Missing);
    }
    let metadata = own_metadata(path)?;
    if metadata.is_file() && is_online_only(&metadata) {
        return Ok(Presence::OnlineOnly);
    }
    let is_same = open(path)
        .and_then(|file| Ok(holds(file, content)?))
        .with_context(|| format!("Could not compare {}", path.display()))?;
    ensure!(
        is_same,
        "{} exists with another content. RustCapX replaces no file, so remove it yourself first",
        path.display()
    );
    Ok(Presence::Identical)
}

/// Creates a file unless it is there already. Never replaces one.
pub(super) fn create(path: &Path, content: &[u8]) -> Result<Applied> {
    let mut created = false;
    let current = presence(path, content)?;
    ensure!(current != Presence::OnlineOnly, super::ONLINE_ONLY);
    if current == Presence::Missing {
        match storage::write_new(path, content) {
            Ok(()) => created = true,
            // Another program was faster. Its file has to hold the same.
            Err(error) if is_taken(&error) => {
                let current = presence(path, content)?;
                ensure!(current != Presence::OnlineOnly, super::ONLINE_ONLY);
                ensure!(
                    current != Presence::Missing,
                    "{} was removed while it was saved",
                    path.display()
                );
            }
            Err(error) => return Err(error),
        }
    }
    Ok(Applied {
        path: path.to_owned(),
        created,
    })
}

fn is_taken(error: &anyhow::Error) -> bool {
    let error = error.downcast_ref::<io::Error>();
    error.is_some_and(|error| error.kind() == io::ErrorKind::AlreadyExists)
}

/// The properties of what a path itself names. Fails for a link, which stands for another place.
fn own_metadata(path: &Path) -> Result<Metadata> {
    let look = || {
        let metadata = fs::symlink_metadata(path)?;
        let is_link = metadata.is_symlink() || system::leads_away(path, &metadata)?;
        io::Result::Ok((metadata, is_link))
    };
    let (metadata, is_link) =
        look().with_context(|| format!("Could not check {}", path.display()))?;
    ensure!(
        !is_link,
        "{} is a link. No link is followed, so use the place it leads to",
        path.display()
    );
    Ok(metadata)
}

/// Opens a file for reading without following a link or starting a download.
fn open(path: &Path) -> Result<File> {
    let metadata = own_metadata(path)?;
    ensure!(metadata.is_file(), "it is not a file");
    ensure!(!is_online_only(&metadata), ONLINE_ONLY);
    let file = system::open(path)?;
    // A link could have taken the place of the file after the look at it.
    ensure!(system::is_own(path, &file)?, "another file took its place");
    Ok(file)
}

fn holds(file: File, content: &[u8]) -> io::Result<bool> {
    let mut rest = content;
    let mut input = BufReader::with_capacity(64 * 1024, file);
    loop {
        let part = input.fill_buf()?;
        if part.is_empty() {
            return Ok(rest.is_empty());
        }
        let Some(after) = rest.strip_prefix(part) else {
            return Ok(false);
        };
        rest = after;
        let length = part.len();
        input.consume(length);
    }
}

#[cfg(windows)]
mod system {
    use anyhow::{Result, bail, ensure};
    use std::fs::{File, Metadata, OpenOptions};
    use std::io;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::{Component, Path, Prefix};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        FileAttributeTagInfo, GetDriveTypeW, GetFileInformationByHandle,
        GetFileInformationByHandleEx,
    };

    /// What marks a file whose content is elsewhere, and a folder whose names are. The attributes
    /// are part of a directory listing, so nothing has to be opened to see them.
    const ONLINE: u32 = FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

    /// `DRIVE_REMOTE` in WinBase.h.
    const NETWORK_DRIVE: u32 = 4;

    pub fn is_online_only(metadata: &Metadata) -> bool {
        metadata.file_attributes() & ONLINE != 0
    }

    /// Refuses network paths, devices and network drives. Asking for the type of a drive needs no
    /// connection.
    pub fn ensure_local_drive(path: &Path) -> Result<()> {
        let drive = match path.components().next() {
            Some(Component::Prefix(prefix)) => prefix.kind(),
            _ => bail!("it names no drive"),
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = drive else {
            bail!("it is not on a drive of this computer");
        };
        let root = [letter, b':', b'\\', 0].map(u16::from);
        // SAFETY: the path ends with a zero and outlives the call.
        let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
        ensure!(kind != NETWORK_DRIVE, "it is on a network drive");
        Ok(())
    }

    /// Whether a reparse point that is no link can stand for another place all the same.
    ///
    /// OneDrive and others keep their folders and files as reparse points of the Cloud Files API.
    /// Those stay where they are. Windows shows them to some programs and hides them from others.
    pub fn leads_away(path: &Path, metadata: &Metadata) -> io::Result<bool> {
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            return Ok(false);
        }
        let entry = open_entry(path)?;
        let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
        // SAFETY: the handle is open, and `info` outlives the call and has the size it is told.
        let known = unsafe {
            GetFileInformationByHandleEx(
                entry.as_raw_handle(),
                FileAttributeTagInfo,
                (&raw mut info).cast(),
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        };
        if known == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(!is_cloud_tag(info.ReparseTag))
    }

    /// `IO_REPARSE_TAG_CLOUD` to `IO_REPARSE_TAG_CLOUD_F` in winnt.h.
    pub fn is_cloud_tag(tag: u32) -> bool {
        const VARIANT: u32 = 0xF000;
        tag & !VARIANT == 0x9000_001A
    }

    /// Asks the filter of a sync program to download nothing for this handle.
    pub fn open(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_NO_RECALL)
            .open(path)
    }

    /// Whether the path itself names an open file, so that no link led to it.
    pub fn is_own(path: &Path, file: &File) -> io::Result<bool> {
        Ok(identity(&open_entry(path)?)? == identity(file)?)
    }

    /// Opens what a path itself names, even a link or a folder, without a right to its content.
    fn open_entry(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .access_mode(0)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_OPEN_NO_RECALL,
            )
            .open(path)
    }

    /// The volume of an open file and its number there.
    fn identity(file: &File) -> io::Result<[u32; 3]> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the handle is open, and `info` outlives the call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok([
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ])
    }
}

/// Other systems have links, but do not tell which drives and files are online.
#[cfg(not(windows))]
mod system {
    use anyhow::Result;
    use std::fs::{self, File, Metadata};
    use std::io;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    pub fn is_online_only(_: &Metadata) -> bool {
        false
    }

    pub fn ensure_local_drive(_: &Path) -> Result<()> {
        Ok(())
    }

    pub fn leads_away(_: &Path, _: &Metadata) -> io::Result<bool> {
        Ok(false)
    }

    pub fn open(path: &Path) -> io::Result<File> {
        File::open(path)
    }

    pub fn is_own(path: &Path, file: &File) -> io::Result<bool> {
        let (entry, file) = (fs::symlink_metadata(path)?, file.metadata()?);
        Ok((entry.dev(), entry.ino()) == (file.dev(), file.ino()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn a_file_holds_a_content_or_not() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("file");
        let content = b"0123456789".repeat(20_000);
        fs::write(&path, &content).unwrap();
        let holds = |content: &[u8]| holds(File::open(&path).unwrap(), content).unwrap();
        assert!(holds(&content));
        assert!(!holds(&content[1..]));
        assert!(!holds(&content[..content.len() - 1]));
        assert!(!holds(&[content.as_slice(), content.as_slice()].concat()));
        let mut changed = content.clone();
        changed[150_000] = b'x';
        assert!(!holds(&changed));
        assert!(!holds(b""));
        fs::write(&path, b"").unwrap();
        assert!(holds(b""));
    }

    #[test]
    fn a_file_is_read_up_to_its_limit() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("file");
        fs::write(&path, b"abc").unwrap();
        let id = ContentId::of(b"abc");
        assert_eq!(read(&path, id, 3).unwrap(), b"abc");
        assert!(
            read(&path, id, 2)
                .unwrap_err()
                .to_string()
                .contains("2 bytes")
        );
        assert!(read(&path, ContentId::of(b"abd"), 3).is_err());
        assert!(read(folder.path(), id, 3).is_err());
    }

    #[test]
    fn a_folder_that_does_not_exist_yet_can_be_inside() {
        let folder = TempDir::new().unwrap();
        let outer = folder.path().join("outer");
        fs::create_dir(&outer).unwrap();
        assert!(is_inside(&outer, &outer));
        assert!(is_inside(&outer.join("new").join("newer"), &outer));
        assert!(!is_inside(folder.path(), &outer));
        assert!(!is_inside(&folder.path().join("outer 2"), &outer));
        assert!(!is_inside(&outer, &folder.path().join("missing")));
    }

    #[cfg(windows)]
    #[test]
    fn only_reparse_points_of_the_cloud_files_api_stay_in_place() {
        // The plain tag, the one of OneDrive and the last one.
        for tag in [0x9000_001A, 0x9000_701A, 0x9000_F01A] {
            assert!(system::is_cloud_tag(tag), "{tag:#x}");
        }
        // A symbolic link, a junction, an app alias, a projected file and none at all.
        for tag in [0xA000_000C, 0xA000_0003, 0x8000_001B, 0x9000_001C, 0] {
            assert!(!system::is_cloud_tag(tag), "{tag:#x}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn network_paths_are_refused_without_a_connection() {
        for path in [
            r"\\server.invalid\share\folder",
            r"\\?\UNC\server.invalid\share",
            r"\\.\COM1",
        ] {
            let error = ensure_local(Path::new(path)).unwrap_err();
            assert!(format!("{error:#}").contains("not on a drive"), "{error:#}");
        }
    }
}
