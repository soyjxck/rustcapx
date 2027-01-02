//! One-shot exchange. Folder paths, previews and disclosure choices are session-only.
mod folder;
mod inbox;

use super::{
    Desktop, Page,
    language::Language,
    records::{Completed, Job, OpenMode, Selection},
    ui::*,
};
use crate::{
    model::Session,
    sharing::{self, Content, Item, Listing, Preview},
    sync_folder::{Applied, MAX_NOTE_CHARS},
};
use anyhow::Result;
use folder::Status;
use gpui::{Context, Div, prelude::*};
use std::{path::PathBuf, sync::Arc};

#[derive(Default)]
pub(super) struct State {
    folder: Option<PathBuf>,
    status: Status,
    last_copy: Option<Item>,
    query: String,
    show_setup: bool,
    generation: u64,
    full: bool,
    approved: bool,
    note: String,
    preview: Option<Preview>,
    inbox: Option<Listing>,
    inspected: Option<(String, Vec<String>)>,
}

impl State {
    pub(super) fn reset_preview(&mut self) {
        self.note.clear();
        self.update(false);
    }

    fn update(&mut self, full: bool) {
        self.generation = self.generation.wrapping_add(1);
        self.preview = None;
        self.approved = false;
        self.full = full;
        if full {
            self.note.clear();
        }
    }

    fn edit_note(&mut self, value: String) {
        if self.full {
            return;
        }
        let note: String = value.chars().take(MAX_NOTE_CHARS).collect();
        if self.note != note {
            self.note = note;
            self.update(false);
        }
    }

    fn approve(&mut self, generation: u64, approved: bool) {
        if self.generation == generation
            && self.full
            && self.preview.as_ref().is_some_and(|preview| {
                preview.item.kind == Content::Archive
                    && !preview.present
                    && preview.item.state.problem().is_none()
            })
        {
            self.approved = approved;
        }
    }

    fn forget(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Self::default()
        };
    }

    fn select_folder(&mut self, path: PathBuf) {
        self.forget();
        self.folder = Some(path);
    }

    fn invalidate_listing(&mut self) -> Option<PathBuf> {
        let path = self.folder.clone()?;
        self.update(self.full);
        self.status = Status::Unchecked;
        self.inbox = None;
        self.inspected = None;
        Some(path)
    }

    fn begin_check(&mut self) -> Option<Request> {
        self.invalidate_listing().map(Request::List)
    }

    fn begin_create(&mut self) -> Option<Request> {
        if !matches!(self.status, Status::Checked { exists: false, .. }) {
            return None;
        }
        self.invalidate_listing().map(Request::Create)
    }

    fn ready(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| {
            !p.present
                && p.item.state.problem().is_none()
                && match p.item.kind {
                    Content::Summary => !self.full,
                    Content::Archive => self.full && self.approved,
                }
        })
    }
}

/// The worker always sees the exact snapshot selected by the user.
pub(super) struct Snapshot {
    folder: PathBuf,
    generation: u64,
    selection: Selection,
    data: Arc<Session>,
    note: String,
    approved: bool,
}

pub(super) enum Request {
    Preview(Snapshot, Content),
    Send(Snapshot, Item),
    List(PathBuf),
    Create(PathBuf),
    Inspect(PathBuf, String),
    Open(PathBuf, String),
    Import(PathBuf, String, PathBuf),
}

pub(super) enum Response {
    Preview(u64, Selection, Preview),
    Sent(PathBuf, Item, bool),
    Listed(PathBuf, Result<(Listing, bool)>),
    Inspected(PathBuf, String, Vec<String>),
    Opened(String, Session),
    Imported(Applied, Session),
}

impl Request {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Preview(..) => "Preparing a sharing preview",
            Self::Send(..) => "Writing a shared copy",
            Self::List(..) => "Checking the local RustCapX folder",
            Self::Create(..) => "Creating the RustCapX folder",
            Self::Inspect(..) => "Verifying a shared summary",
            Self::Open(..) => "Verifying a shared copy",
            Self::Import(..) => "Saving an original shared copy",
        }
    }
    pub(super) fn run(self) -> Result<Response> {
        Ok(match self {
            Self::Preview(s, kind) => Response::Preview(
                s.generation,
                s.selection,
                sharing::preview(&s.folder, &s.data, s.selection.run, kind, &s.note)?,
            ),
            Self::Send(s, expected) => {
                let created = sharing::send(
                    &s.folder,
                    &s.data,
                    s.selection.run,
                    &expected,
                    &s.note,
                    s.approved,
                )?;
                Response::Sent(s.folder, expected, created)
            }
            Self::List(folder) => {
                let list = folder::check(&folder);
                Response::Listed(folder, list)
            }
            Self::Create(folder) => {
                let list = folder::create(&folder);
                Response::Listed(folder, list)
            }
            Self::Inspect(folder, id) => {
                let lines = sharing::inspect(&folder, &id)?.lines();
                Response::Inspected(folder, id, lines)
            }
            Self::Open(folder, id) => {
                let data = sharing::receive(&folder, &id, None)?;
                Response::Opened(id, data)
            }
            Self::Import(folder, id, library) => {
                let (file, data) = sharing::import(&folder, &id, &library)?;
                Response::Imported(file, data)
            }
        })
    }
}

impl Desktop {
    pub(super) fn exchange_result(&mut self, result: Response) {
        let lang = self.prefs.language;
        match result {
            Response::Preview(generation, selection, preview) => {
                if self.page == Page::Exchange
                    && self.exchange.generation == generation
                    && selection == self.current
                {
                    self.exchange.preview = Some(preview);
                    self.exchange.approved = false;
                }
            }
            Response::Sent(folder, item, wrote) => {
                if self.exchange.folder.as_ref() == Some(&folder) {
                    self.exchange.inbox = None;
                    self.exchange.inspected = None;
                    self.exchange.status = Status::Written;
                    self.exchange.last_copy = Some(item);
                }
                self.inform(lang.text(if wrote {
                    "Saved locally. Check your sync app for delivery."
                } else {
                    "An identical copy already exists locally."
                }));
            }
            Response::Listed(folder, result) => {
                if self.exchange.folder.as_ref() == Some(&folder) {
                    self.exchange.inspected = None;
                    match result {
                        Ok((list, exists)) => {
                            self.exchange.status = Status::Checked {
                                exists,
                                at: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
                            };
                            self.exchange.inbox = Some(list);
                        }
                        Err(error) => {
                            self.exchange.inbox = None;
                            self.exchange.status = Status::Unavailable(format!("{error:#}"));
                        }
                    }
                }
            }
            Response::Inspected(folder, id, lines) => {
                if self.exchange.folder.as_ref() == Some(&folder) {
                    self.exchange.inspected = Some((id, lines));
                }
            }
            Response::Opened(id, data) => {
                self.insert(data, None, true, false);
                self.inform(lang.message(
                    "Opened shared run {} in memory. Use Save original on Share to preserve unknown fields.",
                    [id[..12].to_owned()]
                ));
            }
            Response::Imported(file, data) => {
                let message = if file.created {
                    "Saved the exact shared archive at {}"
                } else {
                    "An identical archive was already saved at {}"
                };
                let name = file.path.display().to_string();
                if self
                    .records
                    .iter()
                    .any(|r| r.path.as_ref() == Some(&file.path))
                {
                    self.enqueue_paths(vec![file.path]);
                } else {
                    self.dispatch(Ok(Completed::Opened(
                        file.path,
                        Arc::new(data),
                        OpenMode::Analyze,
                    )));
                }
                self.refresh_library();
                self.inform(lang.message(message, [name]));
            }
        }
    }

    fn snapshot(&self, folder: PathBuf) -> Snapshot {
        Snapshot {
            folder,
            generation: self.exchange.generation,
            selection: self.current,
            data: Arc::clone(&self.selected().data),
            note: self.exchange.note.clone(),
            approved: self.exchange.approved,
        }
    }

    fn can_exchange(&self) -> bool {
        !self.live.busy() && !self.jobs.busy()
    }

    pub(super) fn exchange_page(&mut self, cx: &mut Context<Self>) -> Div {
        col()
            .w_full()
            .gap(px(12.))
            .child(self.exchange_folder(cx))
            .child(self.exchange_outbox(cx))
            .child(self.exchange_inbox(cx))
    }

    fn can_preview_copy(&self) -> bool {
        self.page == Page::Exchange
            && self.can_exchange()
            && self.exchange.folder.is_some()
            && self.exchange.status.usable()
    }

    fn preview_copy(&mut self) {
        if !self.can_preview_copy() {
            return;
        }
        let Some(folder) = self.exchange.folder.clone() else {
            return;
        };
        let kind = if self.exchange.full {
            Content::Archive
        } else {
            Content::Summary
        };
        self.exchange.update(self.exchange.full);
        self.jobs
            .push(Job::Exchange(Request::Preview(self.snapshot(folder), kind)));
    }

    // A retained click must still refer to the exact preview shown to the user.
    fn write_shared_copy(&mut self, generation: u64) {
        if !self.can_preview_copy()
            || self.exchange.generation != generation
            || !self.exchange.ready()
        {
            return;
        }
        let (Some(folder), Some(preview)) = (&self.exchange.folder, &self.exchange.preview) else {
            return;
        };
        let request = Request::Send(self.snapshot(folder.clone()), preview.item.clone());
        self.exchange.reset_preview();
        self.jobs.push(Job::Exchange(request));
    }

    fn exchange_outbox(&mut self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let full = self.exchange.full;
        let can_preview = self.can_preview_copy();
        let mut panel = card(p)
            .child(heading(lang.text("Send one run"), p))
            .child(self.run_select(cx))
            .child(
                row()
                    .flex_wrap()
                    .child(button(
                        "exchange-summary",
                        lang.text("Summary"),
                        !full,
                        true,
                        cx,
                        |app| {
                            if app.exchange.full {
                                app.exchange.reset_preview();
                            }
                        },
                    ))
                    .child(button(
                        "exchange-archive",
                        lang.text("Full archive"),
                        full,
                        true,
                        cx,
                        |app| {
                            if !app.exchange.full {
                                app.exchange.update(true);
                            }
                        },
                    )),
            );
        if full {
            panel = panel.child(label(lang.text(sharing::PRIVACY), 14., p.gold));
        } else {
            panel = panel
                .child(label(
                    lang.text("Rounded measurements and your optional public note. Game and hardware names are omitted. Summaries cannot be reopened as recordings."),
                    13., p.muted,
                ))
                .child(input(
                    "exchange-note",
                    self.exchange.note.clone(),
                    lang.message("Public note · up to {} characters · avoid private details", [MAX_NOTE_CHARS.to_string()]),
                    cx,
                    |app, value| {
                        if app.page == Page::Exchange {
                            app.exchange.edit_note(value);
                        }
                    },
                ).w_full().flex_none());
        }
        let mut actions = row().flex_wrap().child(button(
            "exchange-preview",
            lang.text("Preview copy"),
            false,
            can_preview,
            cx,
            Self::preview_copy,
        ));
        if !can_preview {
            actions = actions.child(label(
                lang.text(
                    "Check a folder first and wait for recording or file operations to finish.",
                ),
                13.,
                p.muted,
            ));
        }
        panel = panel.child(actions);
        if let (Some(preview), Some(root)) = (&self.exchange.preview, &self.exchange.folder) {
            let generation = self.exchange.generation;
            let mut review = col()
                .w_full()
                .gap(px(8.))
                .p(px(12.))
                .rounded_md()
                .bg(p.tile)
                .child(
                    row()
                        .flex_wrap()
                        .child(label(
                            lang.text(preview.item.kind.label()),
                            14.,
                            if full { p.gold } else { p.green },
                        ))
                        .child(label(
                            lang.message("{} bytes", [preview.item.bytes.to_string()]),
                            13.,
                            p.muted,
                        ))
                        .child(inbox::copy_id(
                            "exchange-preview-id",
                            &preview.item.id,
                            lang,
                            cx,
                        )),
                )
                .child(label(
                    lang.message(
                        "Destination · {}",
                        [crate::sync_folder::SyncFolder::destination(root)
                            .display()
                            .to_string()],
                    ),
                    13.,
                    p.text,
                ))
                .child(label(&preview.description, 13., p.text));
            if let Some(problem) = preview.item.state.problem() {
                review = review
                    .child(label(
                        lang.text("Online-only copy found. Contents have not been compared."),
                        14.,
                        p.gold,
                    ))
                    .child(label(lang.text(problem), 13., p.muted));
            } else if preview.present {
                review = review.child(label(
                    lang.text("Identical copy already present"),
                    14.,
                    p.green,
                ));
            } else {
                if full {
                    review = review.child(toggle(
                        "exchange-consent",
                        lang.text("I want to share the full run, including identifying data."),
                        self.exchange.approved,
                        true,
                        cx,
                        move |app, approved| app.exchange.approve(generation, approved),
                    ));
                }
                review = review
                    .child(label(
                        lang.text("Your sync app may send this file immediately and keep copies, including the file date."),
                        13., p.muted,
                    ))
                    .child(row().child(button(
                        "exchange-write", lang.text("Write shared copy"), true,
                        can_preview && self.exchange.ready(), cx,
                        move |app| app.write_shared_copy(generation),
                    )));
            }
            panel = panel.child(review);
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn building_the_share_page_does_not_check_create_or_authorize(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let desktop = cx.new(|_| Desktop::default());
        desktop.update(cx, |app, cx| {
            begin_frame(Palette::new(app.prefs.appearance), cx);
            app.navigate(Page::Exchange);
            app.exchange.select_folder(root.path().to_owned());
            app.exchange.show_setup = true;
            let _ = app.exchange_page(cx);
            assert!(matches!(app.exchange.status, Status::Unchecked));
            assert!(app.exchange.inbox.is_none() && !app.jobs.busy());

            let check = app.exchange.begin_check().unwrap().run().unwrap();
            app.exchange_result(check);
            app.exchange.update(true);
            let snapshot = app.snapshot(root.path().to_owned());
            let review = Request::Preview(snapshot, Content::Archive).run().unwrap();
            app.exchange_result(review);
            let _ = app.exchange_page(cx);
            assert!(app.exchange.preview.is_some());
            assert!(!app.exchange.approved && !app.exchange.ready());
            assert!(!app.jobs.busy() && app.pins.is_empty());
            assert_eq!(root.path().read_dir().unwrap().count(), 0);
        });
    }

    #[test]
    fn replay_countdown_blocks_background_exchange() {
        let mut app = Desktop::default();
        app.prefs.source = crate::desktop::settings::Source::Replay;
        app.prefs.delay_s = 30;
        assert!(app.can_exchange());
        app.toggle_capture();
        assert!(app.live.busy());
        assert!(!app.can_exchange());
        app.toggle_capture();
        assert!(app.can_exchange());
    }

    #[test]
    fn submitted_snapshot_keeps_the_approved_run_only() {
        let mut app = Desktop::default();
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().to_owned();
        app.navigate(Page::Exchange);
        app.exchange.select_folder(folder.clone());
        app.exchange.update(true);
        let review = Request::Preview(app.snapshot(folder.clone()), Content::Archive)
            .run()
            .unwrap();
        app.exchange_result(review);
        let receipt = app.exchange.preview.as_ref().unwrap().item.clone();
        let denied = Request::Send(app.snapshot(folder.clone()), receipt.clone());
        assert!(denied.run().is_err());
        assert!(sharing::list(&folder).unwrap().items.is_empty());
        app.exchange.approved = true;
        let request = Request::Send(app.snapshot(folder.clone()), receipt.clone());
        let old = app.selected().data.runs[app.current.run].id.clone();
        app.select(Selection {
            record: app.current.record,
            run: 1,
        });
        assert_ne!(old, app.selected().data.runs[app.current.run].id);
        assert!(!app.exchange.ready());
        let sent = request.run().unwrap();
        app.exchange_result(sent);
        let items = sharing::list(&folder).unwrap().items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, receipt.id);
        assert_eq!(
            sharing::receive(&folder, &receipt.id, None).unwrap().runs[0].id,
            old
        );
    }

    #[test]
    fn editing_a_note_invalidates_inflight_and_current_previews() {
        let mut app = Desktop::default();
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().to_owned();
        app.navigate(Page::Exchange);
        app.exchange.select_folder(folder.clone());
        app.exchange.edit_note("one".into());
        let pending = Request::Preview(app.snapshot(folder.clone()), Content::Summary);
        app.exchange.edit_note("two".into());
        app.exchange_result(pending.run().unwrap());
        assert!(!app.exchange.ready());
        let current = Request::Preview(app.snapshot(folder.clone()), Content::Summary);
        app.exchange_result(current.run().unwrap());
        assert!(app.exchange.ready());
        assert!(
            app.exchange
                .preview
                .as_ref()
                .unwrap()
                .description
                .contains("two")
        );
        app.exchange.edit_note("three".into());
        assert!(!app.exchange.ready());
        app.navigate(Page::Library);
        assert!(app.exchange.note.is_empty());
    }

    #[test]
    fn summary_note_limit_counts_characters_and_an_archive_rejects_late_edits() {
        let mut state = State::default();
        state.edit_note("é".repeat(MAX_NOTE_CHARS + 1));
        assert_eq!(state.note, "é".repeat(MAX_NOTE_CHARS));
        state.update(true);
        state.edit_note("late input".into());
        assert!(state.note.is_empty());
        assert!(state.full);
    }

    #[test]
    fn stale_consent_and_write_controls_cannot_authorize_a_new_preview() {
        let mut app = Desktop::default();
        let root = tempfile::tempdir().unwrap();
        app.navigate(Page::Exchange);
        app.exchange.select_folder(root.path().to_owned());
        let check = app.exchange.begin_check().unwrap().run().unwrap();
        app.exchange_result(check);
        let preview = |app: &mut Desktop| {
            app.exchange.update(true);
            let snapshot = app.snapshot(root.path().to_owned());
            let review = Request::Preview(snapshot, Content::Archive).run().unwrap();
            app.exchange_result(review);
            app.exchange.generation
        };
        let previous = preview(&mut app);
        let current = preview(&mut app);
        app.exchange.approve(previous, true);
        assert!(!app.exchange.ready());
        app.write_shared_copy(current);
        assert!(!app.jobs.busy());
        app.exchange.approve(current, true);
        assert!(app.exchange.ready());
        app.write_shared_copy(previous);
        assert!(!app.jobs.busy());
        assert!(app.exchange.ready());
        app.exchange.approve(current, false);
        assert!(!app.exchange.ready());
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn reopening_current_record_drops_archive_consent() {
        let mut app = Desktop::default();
        let file = PathBuf::from("record.json");
        app.records[0].path = Some(file.clone());
        let data = app.selected().data.clone();
        app.navigate(Page::Exchange);
        app.exchange.update(true);
        app.exchange.approved = true;
        app.dispatch(Ok(Completed::Opened(file, data, OpenMode::Analyze)));
        assert_eq!(app.page, Page::Analysis);
        app.navigate(Page::Exchange);
        assert!(!app.exchange.full && !app.exchange.approved);
    }

    #[test]
    fn import_keeps_exact_bytes_including_fields_unknown_to_this_version() {
        use sha2::{Digest, Sha256};
        let mut app = Desktop::default();
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().to_owned();
        let library = folder.join("library");
        app.prefs.recordings = library.clone();
        let sync = crate::sync_folder::SyncFolder::open(&folder).unwrap();
        let original = sync.preview_full_run(&app.selected().data, 0).unwrap();
        original.apply(true).unwrap();
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(original.path()).unwrap()).unwrap();
        value["newer_version_field"] = serde_json::json!({"kept":42});
        let bytes = serde_json::to_vec(&value).unwrap();
        let id = format!("{:x}", Sha256::digest(&bytes));
        let incoming = sync.path().join(format!("rustcapx-run-{id}.rustcapx.json"));
        crate::storage::write_new(&incoming, &bytes).unwrap();
        let result = Request::Import(folder, id.clone(), library.clone())
            .run()
            .unwrap();
        app.exchange_result(result);
        let saved = app.selected().path.as_ref().unwrap();
        assert!(saved.starts_with(library));
        assert!(
            saved
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&format!("RustCapX-shared-{}", &id[..8]))
        );
        assert!(!app.selected().unsaved);
        assert_eq!(std::fs::read(saved).unwrap(), bytes);
    }

    #[test]
    fn summary_from_previous_folder_is_ignored() {
        let mut app = Desktop::default();
        app.exchange.select_folder("current".into());
        app.exchange_result(Response::Inspected(
            "previous".into(),
            "id".into(),
            vec!["stale".into()],
        ));
        assert!(app.exchange.inspected.is_none());
        app.exchange_result(Response::Inspected(
            "current".into(),
            "id".into(),
            vec!["summary".into()],
        ));
        assert_eq!(app.exchange.inspected.as_ref().unwrap().1, ["summary"]);
        app.exchange.select_folder("another".into());
        assert!(app.exchange.inspected.is_none());
    }

    #[test]
    fn disclosing_an_archive_needs_its_own_current_preview() {
        let mut state = State::default();
        state.select_folder("example".into());
        state.update(true);
        state.approved = true;
        assert!(!state.ready());
        state.select_folder("elsewhere".into());
        assert!(!state.approved && !state.full && !state.ready());
    }

    #[test]
    fn a_delayed_preview_cannot_approve_another_run() {
        let mut app = Desktop::default();
        let dir = tempfile::tempdir().unwrap();
        app.navigate(Page::Exchange);
        app.exchange.select_folder(dir.path().to_path_buf());
        let r = Request::Preview(app.snapshot(dir.path().to_path_buf()), Content::Summary)
            .run()
            .unwrap();
        app.select(Selection {
            record: app.current.record,
            run: 1,
        });
        app.exchange_result(r);
        assert!(app.exchange.preview.is_none());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn full_consent_resets_on_navigation() {
        let mut app = Desktop::default();
        app.navigate(Page::Exchange);
        app.exchange.update(true);
        app.exchange.approved = true;
        app.navigate(Page::Analysis);
        app.navigate(Page::Exchange);
        assert!(!app.exchange.full && !app.exchange.approved);
    }
}
