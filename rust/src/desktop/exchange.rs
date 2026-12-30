//! One-shot exchange. Folder paths, previews and disclosure choices are session-only.
use super::{
    Desktop, Page,
    records::{Completed, Job, OpenMode, Selection},
    settings::path_row,
    theme::*,
};
use crate::{
    model::Session,
    platform,
    sharing::{self, Content, Item, Listing, Preview},
    sync_folder::{Applied, MAX_NOTE_CHARS},
};
use anyhow::Result;
use egui::{Label, RichText, Ui};
use std::{path::PathBuf, sync::Arc};

#[derive(Default)]
pub(super) struct State {
    folder: Option<PathBuf>,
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

    fn select_folder(&mut self, path: PathBuf) {
        self.reset_preview();
        self.inbox = None;
        self.inspected = None;
        self.folder = Some(path);
    }

    fn ready(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| {
            !p.present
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
    Inspect(PathBuf, String),
    Open(PathBuf, String),
    Import(PathBuf, String, PathBuf),
}

pub(super) enum Response {
    Preview(u64, Selection, Preview),
    Sent(PathBuf, bool),
    Listed(PathBuf, Listing),
    Inspected(PathBuf, String, Vec<String>),
    Opened(String, Session),
    Imported(Applied, Session),
}

impl Request {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Preview(..) => "Preparing a sharing preview",
            Self::Send(..) => "Writing a shared copy",
            Self::List(..) => "Listing shared copies",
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
                Response::Sent(s.folder, created)
            }
            Self::List(folder) => {
                let list = sharing::list(&folder)?;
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
            Response::Sent(folder, wrote) => {
                if self.exchange.folder.as_ref() == Some(&folder) {
                    self.exchange.inbox = None;
                }
                self.inform(if wrote {
                    "Wrote a new copy to the sharing folder."
                } else {
                    "An identical copy already exists."
                });
            }
            Response::Listed(folder, list) => {
                if self.exchange.folder.as_ref() == Some(&folder) {
                    self.exchange.inbox = Some(list);
                    self.exchange.inspected = None;
                }
            }
            Response::Inspected(folder, id, lines) => {
                if self.exchange.folder.as_ref() == Some(&folder) {
                    self.exchange.inspected = Some((id, lines));
                }
            }
            Response::Opened(id, data) => {
                self.insert(data, None, true, false);
                self.inform(format!("Opened shared run {} in memory. Use Save original on Share to preserve unknown fields.",&id[..12]));
            }
            Response::Imported(file, data) => {
                let message = if file.created {
                    "Saved the exact shared archive"
                } else {
                    "An identical archive was already saved"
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
                self.inform(format!("{message} at {name}"));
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

    pub(super) fn exchange_page(&mut self, ui: &mut Ui) {
        let pal = colors(ui);
        panel(ui).show(ui,|ui|{
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui|{
                section(ui,"Exchange folder");
                badge(ui,"Manual",pal.neutral);
            });
            small(ui,"Choose a local folder. If another app syncs it, anyone with access may receive what you write. RustCap never watches it or signs you in.");
            if self.live.busy() {small(ui,"Sharing pauses while a recording, countdown or replay is active.");}
            if ui.add_enabled_ui(self.can_exchange(),|ui|path_row(ui,"This session only",self.exchange.folder.as_deref(),"Choose…")).inner{
                match self.picker(platform::select_folder){
                    Ok(Some(path))=>self.exchange.select_folder(path),
                    Ok(None)=>{},
                    Err(e)=>self.fail(e),
                }
            }
        });
        panel(ui).show(ui,|ui|{
            ui.set_width(ui.available_width());
            section(ui,"Send one run");
            self.run_select(ui);
            ui.horizontal_wrapped(|ui|{
                if option(ui,"Summary",!self.exchange.full).clicked() && self.exchange.full {
                    self.exchange.reset_preview();
                }
                if option(ui,"Full archive",self.exchange.full).clicked() && !self.exchange.full{
                    self.exchange.update(true);
                }
            });
            let kind=if self.exchange.full{
                ui.colored_label(pal.gold,sharing::PRIVACY);
                Content::Archive
            } else {
                small(ui,"Rounded measurements and your optional public note. Game and hardware names are omitted. Summaries cannot be reopened as recordings.");
                if ui.add(field(&mut self.exchange.note)
                    .hint_text("Public note · up to 80 characters · avoid private details")
                    .desired_width(ui.available_width()).char_limit(MAX_NOTE_CHARS)).changed(){
                    self.exchange.update(false);
                }
                Content::Summary
            };
            let folder=self.exchange.folder.clone();
            let idle=self.can_exchange();
            if ui.add_enabled(idle && folder.is_some(),secondary("Preview copy")).clicked()
                && let Some(path)=folder.clone() {
                self.exchange.update(self.exchange.full);
                self.jobs.push(Job::Exchange(Request::Preview(self.snapshot(path),kind)));
            }
            if let Some(preview)=&self.exchange.preview {
                ui.separator();
                ui.horizontal_wrapped(|ui|{
                    badge(ui,preview.item.kind.label(),if self.exchange.full{pal.gold}else{pal.trace});
                    small(ui,format!("{} bytes",preview.item.bytes));
                    ui.add(Label::new(RichText::new(&preview.item.id).monospace().color(pal.muted)).truncate())
                        .on_hover_text(&preview.item.id);
                });
                small(ui,&preview.description);
                if let Some(problem)=preview.item.state.problem(){
                    ui.colored_label(pal.gold,"Online-only copy found. Contents have not been compared.");
                    small(ui,problem);
                } else if preview.present{
                    badge(ui,"Identical copy already present",pal.trace);
                }else{
                    if self.exchange.full{
                        ui.checkbox(&mut self.exchange.approved,"I want to share the full run, including identifying data.");
                    }
                    if ui.add_enabled(idle && self.exchange.ready(),action(ui, "Write shared copy")).clicked()
                        && let Some(path)=folder {
                        let request=Request::Send(self.snapshot(path),preview.item.clone());
                        self.exchange.reset_preview();
                        self.jobs.push(Job::Exchange(request));
                    }
                }
            }
        });
        panel(ui).show(ui,|ui|{
            ui.set_width(ui.available_width());
            let idle=self.can_exchange();
            ui.horizontal_wrapped(|ui|{
                section(ui,"Receive from folder");
                if ui.add_enabled(self.exchange.folder.is_some() && idle,secondary("List copies")).clicked()
                    && let Some(path)=self.exchange.folder.clone() {
                    self.exchange.inbox=None;
                    self.jobs.push(Job::Exchange(Request::List(path)));
                }
            });
            small(ui,"Only open archives from a trusted source. The checksum checks the content, but does not identify the sender.");
            let (Some(listing),Some(folder))=(&self.exchange.inbox,&self.exchange.folder) else{return};
            let entries=&listing.items;
            small(ui,format!("{}   ·   {} items skipped",listing.path.display(),listing.ignored));
            if entries.iter().any(|item| item.kind==Content::Archive){
                small(ui,format!("Save original opens a byte-for-byte copy in {}. Open only keeps known fields in memory. Saving it later can omit newer fields.",self.prefs.recordings.display()));
            }
            for state in [crate::sync_folder::State::OnlineOnly,crate::sync_folder::State::WrongSize]{
                if entries.iter().any(|item|item.state==state) && let Some(reason)=state.problem(){
                    ui.colored_label(pal.gold,reason);
                }
            }
            if entries.is_empty(){small(ui,"No shared copies found.");}
            egui::ScrollArea::vertical().id_salt("inbound").max_height(240.).show_rows(ui,32.,entries.len(),|ui,rows|{
                for item in &entries[rows]{
                    ui.push_id((&item.id,item.kind.label()),|ui|{
                        ui.horizontal(|ui|{
                            if let Some(problem) = item.state.problem() {
                                ui.colored_label(pal.gold,if item.state==crate::sync_folder::State::OnlineOnly {"Online only"}else{"Wrong size"}).on_hover_text(problem);
                            }else if item.kind==Content::Archive{
                                if ui.add_enabled(idle,secondary("Open only")).clicked(){
                                    self.jobs.push(Job::Exchange(Request::Open(folder.clone(),item.id.clone())));
                                }
                                if ui.add_enabled(idle,secondary("Save original")).clicked(){
                                    self.jobs.push(Job::Exchange(Request::Import(folder.clone(),item.id.clone(),self.prefs.recordings.clone())));
                                }
                            }else if ui.add_enabled(idle,secondary("Read summary")).clicked(){
                                self.exchange.inspected = None;
                                self.jobs.push(Job::Exchange(Request::Inspect(folder.clone(),item.id.clone())));
                            }
                            small(ui,item.modified.as_deref().unwrap_or("Unknown date"));
                            small(ui,format!("{} bytes",item.bytes));
                            if ui.add(Label::new(RichText::new(&item.id).monospace()).truncate().sense(egui::Sense::click()))
                                .on_hover_text("Click to copy the full ID").clicked() {
                                ui.ctx().copy_text(item.id.clone());
                            }
                        });
                    });
                }
            });
            if let Some((id,lines))=&self.exchange.inspected {
                ui.separator();
                section(ui,"Verified summary");
                ui.add(Label::new(RichText::new(id).monospace().color(pal.muted)).truncate()).on_hover_text(id);
                for line in lines {
                    small(ui,line);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        app.exchange.note = "one".into();
        let pending = Request::Preview(app.snapshot(folder.clone()), Content::Summary);
        app.exchange.note = "two".into();
        app.exchange.update(false);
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
        app.exchange.note = "three".into();
        app.exchange.update(false);
        assert!(!app.exchange.ready());
        app.navigate(Page::Library);
        assert!(app.exchange.note.is_empty());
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
        let incoming = sync.path().join(format!("rustcap-run-{id}.rustcap.json"));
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
                .starts_with(&format!("RustCap-shared-{}", &id[..8]))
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
