//! The desktop and CLI offer exactly the same disclosure choices. A desktop
//! preview only retains the receipt, never a second copy of a large archive.
use crate::{
    model::Session,
    sync_folder::{self, ExportPreview, Kind, Presence, SharedSummary, State, SyncFolder},
};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::path::{Path, PathBuf};

pub(crate) const PRIVACY: &str = sync_folder::FULL_RUN_WARNING;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Content {
    Summary,
    Archive,
}

impl Content {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Summary => "Summary",
            Self::Archive => "Archive",
        }
    }
}

impl From<Kind> for Content {
    fn from(value: Kind) -> Self {
        match value {
            Kind::Summary => Self::Summary,
            Kind::FullRun => Self::Archive,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Item {
    pub id: String,
    pub kind: Content,
    pub bytes: u64,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Listing {
    pub items: Vec<Item>,
    pub path: PathBuf,
    pub ignored: usize,
}

#[derive(Debug, Serialize)]
pub(crate) struct Preview {
    pub item: Item,
    pub present: bool,
    pub description: String,
}

pub(crate) fn prepare(
    folder: &Path,
    session: &Session,
    index: usize,
    kind: Content,
    note: &str,
) -> Result<(Preview, ExportPreview)> {
    ensure!(index < session.runs.len(), "The selected run is missing");
    ensure!(
        note.is_empty() || kind == Content::Summary,
        "Notes belong to summaries only"
    );
    let folder = SyncFolder::open(folder)?;
    let export = match kind {
        Content::Summary => folder.preview_summary(session, index, note)?,
        Content::Archive => folder.preview_full_run(session, index)?,
    };
    let preview = Preview {
        item: Item {
            id: export.id().to_string(),
            kind,
            bytes: export.size() as u64,
            state: if export.presence() == Presence::OnlineOnly {
                State::OnlineOnly
            } else {
                State::Local
            },
            modified: None,
        },
        present: export.presence() != Presence::Missing,
        description: export.contents().join("\n"),
    };
    Ok((preview, export))
}

#[cfg(any(test, feature = "desktop"))]
pub(crate) fn preview(
    folder: &Path,
    session: &Session,
    index: usize,
    kind: Content,
    note: &str,
) -> Result<Preview> {
    Ok(prepare(folder, session, index, kind, note)?.0)
}

#[cfg(any(test, feature = "desktop"))]
pub(crate) fn send(
    folder: &Path,
    session: &Session,
    index: usize,
    approved: &Item,
    note: &str,
    warning_accepted: bool,
) -> Result<bool> {
    let (preview, export) = prepare(folder, session, index, approved.kind, note)?;
    ensure!(
        &preview.item == approved,
        "Content changed after review. Preview this run again before sharing."
    );
    Ok(export.apply(warning_accepted)?.created)
}

pub(crate) fn list(folder: &Path) -> Result<Listing> {
    let folder = SyncFolder::open(folder)?;
    let listing = folder.list()?;
    let items = listing
        .items
        .into_iter()
        .map(|item| Item {
            id: item.id.to_string(),
            kind: item.kind.into(),
            bytes: item.bytes,
            state: item.state,
            modified: item
                .modified
                .map(chrono::DateTime::<chrono::Utc>::from)
                .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        })
        .collect();
    Ok(Listing {
        items,
        path: folder.path().to_owned(),
        ignored: listing.ignored,
    })
}

fn locate(path: &Path, id: &str, kind: Kind) -> Result<(SyncFolder, sync_folder::Item)> {
    ensure!(
        id.len() == 64
            && id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "Use the complete 64-character lowercase ID shown in the list"
    );
    let folder = SyncFolder::open(path)?;
    let item = folder
        .list()?
        .items
        .into_iter()
        .find(|i| i.kind == kind && i.id.to_string() == id)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "The folder contains no matching {} with that ID",
                Content::from(kind).label()
            )
        })?;
    if let Some(problem) = item.state.problem() {
        anyhow::bail!(problem);
    }
    Ok((folder, item))
}

pub(crate) fn inspect(folder: &Path, id: &str) -> Result<SharedSummary> {
    let (folder, item) = locate(folder, id, Kind::Summary)?;
    folder.read_summary(&item)
}

#[cfg(any(test, feature = "desktop"))]
pub(crate) fn import(
    folder: &Path,
    id: &str,
    library: &Path,
) -> Result<(sync_folder::Applied, Session)> {
    let (folder, item) = locate(folder, id, Kind::FullRun)?;
    let copy = folder.preview_import(&item, library)?;
    let saved = copy.apply()?;
    Ok((saved, copy.into_session()))
}

pub(crate) fn receive(folder: &Path, id: &str, output: Option<&Path>) -> Result<Session> {
    let (folder, item) = locate(folder, id, Kind::FullRun)?;
    let session = match output {
        Some(path) => folder.copy_run_to(&item, path)?,
        None => folder.read_run(&item)?,
    };
    ensure!(
        session.runs.len() == 1 && !session.runs[0].frames.is_empty(),
        "A shared archive must contain exactly one nonempty run"
    );
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Frame, Run};

    fn recording() -> Session {
        let mut run = Run::default();
        run.id.application = "private-game.exe".into();
        run.frames = (1..=5)
            .map(|frame| Frame {
                time_s: frame as f64 * 0.012,
                present_ms: Some(12.),
                ..Default::default()
            })
            .collect();
        Session {
            title: "private-title".into(),
            runs: vec![run],
            ..Default::default()
        }
    }

    #[test]
    fn changes_after_approval_cannot_be_sent() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path();
        let mut record = recording();
        let receipt = preview(folder, &record, 0, Content::Archive, "")
            .unwrap()
            .item;
        assert!(send(folder, &record, 0, &receipt, "", false).is_err());
        record.title.push_str(" changed");
        assert!(send(folder, &record, 0, &receipt, "", true).is_err());
        assert!(list(folder).unwrap().items.is_empty());
        assert_eq!(folder.read_dir().unwrap().count(), 0);
    }

    #[test]
    fn a_note_is_reviewed_and_bound_to_the_id_without_including_game_details() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path();
        let data = recording();
        let note = "Stock settings";
        let review = preview(folder, &data, 0, Content::Summary, note).unwrap();
        assert!(review.description.contains(note));
        assert!(!review.description.contains("private"));
        assert!(preview(folder, &data, 0, Content::Archive, note).is_err());
        assert!(send(folder, &data, 0, &review.item, "New text", false).is_err());
        assert!(send(folder, &data, 0, &review.item, note, false).unwrap());
        assert_eq!(inspect(folder, &review.item.id).unwrap().note, note);
        let first = list(folder).unwrap();
        assert_eq!(first.items.len(), 1);
        assert!(first.items[0].modified.is_some());
        std::fs::write(first.path.join("outside.txt"), "ignored").unwrap();
        assert_eq!(list(folder).unwrap().ignored, 1);
    }

    #[test]
    fn id_kind_and_digest_are_checked_before_opening_a_copy() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path();
        let data = recording();
        let plan = preview(folder, &data, 0, Content::Archive, "").unwrap();
        assert!(send(folder, &data, 0, &plan.item, "", true).unwrap());
        assert!(!send(folder, &data, 0, &plan.item, "", true).unwrap());
        let id = &plan.item.id;
        assert_eq!(receive(folder, id, None).unwrap().runs, data.runs);
        assert!(inspect(folder, id).is_err());
        for invalid in [&id[..60], "../file.json", &"0".repeat(65), &"é".repeat(32)] {
            assert!(receive(folder, invalid, None).is_err());
        }
        let path = SyncFolder::open(folder)
            .unwrap()
            .preview_full_run(&data, 0)
            .unwrap()
            .path()
            .to_owned();
        let mut other = data.clone();
        other.title.push('!');
        let wrong = SyncFolder::open(folder)
            .unwrap()
            .preview_full_run(&other, 0)
            .unwrap();
        // Substitute a structurally valid record with a different content ID.
        wrong.apply(true).unwrap();
        std::fs::copy(wrong.path(), path).unwrap();
        assert!(receive(folder, id, None).is_err());
    }

    #[test]
    fn local_copy_preserves_the_received_bytes_and_never_writes_in_the_inbox() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path();
        let data = recording();
        let sync = SyncFolder::open(folder).unwrap();
        let full = sync.preview_full_run(&data, 0).unwrap();
        full.apply(true).unwrap();
        let bytes = std::fs::read(full.path()).unwrap();
        let mut extended: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        extended["newer_version_field"] = serde_json::json!({"value":42});
        let extended = serde_json::to_vec_pretty(&extended).unwrap();
        use sha2::{Digest, Sha256};
        let id = format!("{:x}", Sha256::digest(&extended));
        let incoming = sync.path().join(format!("rustcapx-run-{id}.rustcapx.json"));
        crate::storage::write_new(&incoming, &extended).unwrap();
        let unsafe_copy = sync.path().join("loopback.json");
        assert!(receive(folder, &id, Some(&unsafe_copy)).is_err());
        assert!(!unsafe_copy.exists());
        let copy = folder.join("local.rustcapx.json");
        assert_eq!(receive(folder, &id, Some(&copy)).unwrap(), data);
        assert_eq!(std::fs::read(&copy).unwrap(), extended);
        assert!(receive(folder, &id, Some(&copy)).is_err());
        let library = folder.join("local");
        let (saved, session) = import(folder, &id, &library).unwrap();
        assert!(saved.created);
        assert_eq!(session, data);
        assert_eq!(std::fs::read(saved.path).unwrap(), extended);
        assert!(!import(folder, &id, &library).unwrap().0.created);
    }
}
