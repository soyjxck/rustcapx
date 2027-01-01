//! Look up IDs in the last explicit listing, without opening any files.
//! Only complete IDs from that listing reach the existing verification worker.
use super::*;
use crate::sync_folder::{MIN_DIGITS, State as Availability};

pub(super) fn copy_id(ui: &mut Ui, id: &str) {
    ui.monospace(id.get(..12).unwrap_or(id)).on_hover_text(id);
    if ui
        .add(secondary("Copy ID"))
        .on_hover_text(format!("Copy all 64 characters\n{id}"))
        .clicked()
    {
        ui.ctx().copy_text(id.to_owned());
    }
}

fn lookup<'a>(items: &'a [Item], query: &str) -> Result<&'a [Item], &'static str> {
    let digits = query.trim();
    if digits.is_empty() {
        return Ok(items);
    }
    if !(MIN_DIGITS..=64).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("Enter 8 to 64 hexadecimal characters from the beginning of a record ID.");
    }
    let digits = digits.to_ascii_lowercase();
    let mut found = items.iter().filter(|item| item.id.starts_with(&digits));
    match (found.next(), found.next()) {
        (Some(item), None) => Ok(std::slice::from_ref(item)),
        (None, _) => Err("No match in this list. Check the folder and sync app, then refresh."),
        (Some(_), Some(_)) => {
            Err("Several copies match. Paste more of the ID or clear the filter to browse.")
        }
    }
}

impl Desktop {
    pub(super) fn exchange_inbox(&mut self, ui: &mut Ui) {
        let pal = colors(ui);
        let idle = self.can_exchange();
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section(ui, "Find a record");
            if ui
                .add_enabled(
                    idle && self.exchange.folder.is_some(),
                    secondary("Refresh list"),
                )
                .clicked()
                && let Some(request) = self.exchange.begin_check()
            {
                self.jobs.push(Job::Exchange(request));
            }
        });
        small(
            ui,
            "Open only trusted copies. RustCapX checks the contents against the ID when you open a file. Anyone can generate an ID.",
        );
        ui.horizontal_wrapped(|ui| {
            let width = (ui.available_width() - 110.).clamp(160., 575.);
            if ui
                .add_enabled(
                    idle && self.exchange.folder.is_some(),
                    field(&mut self.exchange.query)
                        .hint_text("Paste a record ID or its first 8+ characters")
                        .desired_width(width)
                        .char_limit(128),
                )
                .changed()
            {
                self.exchange.inspected = None;
            }
            if !self.exchange.query.is_empty() && ui.add_enabled(idle, secondary("Clear")).clicked()
            {
                self.exchange.query.clear();
                self.exchange.inspected = None;
            }
        });
        let (Some(listing), Some(folder)) = (&self.exchange.inbox, &self.exchange.folder) else {
            small(ui, "Check the folder or refresh to load a local snapshot.");
            return;
        };
        let count = |state| listing.items.iter().filter(|i| i.state == state).count();
        let local = count(Availability::Local);
        let online = count(Availability::OnlineOnly);
        let wrong = listing.items.len() - local - online;
        small(ui, format!("{local} local   ·   {online} online only   ·   {wrong} wrong size   ·   {} skipped", listing.ignored))
            .on_hover_text("Skipped entries include unrelated names, links and conflict copies. RustCapX leaves them in place.");
        for (total, state) in [
            (online, Availability::OnlineOnly),
            (wrong, Availability::WrongSize),
        ] {
            if total > 0
                && let Some(reason) = state.problem()
            {
                ui.colored_label(pal.gold, reason);
            }
        }
        let entries = match lookup(&listing.items, &self.exchange.query) {
            Ok(items) => items,
            Err(reason) => {
                ui.colored_label(pal.gold, reason);
                return;
            }
        };
        if entries.is_empty() {
            small(
                ui,
                "No copies found. After your sync app finishes, refresh this list.",
            );
            return;
        }
        if entries.iter().any(|item| item.kind == Content::Archive) {
            small(
                ui,
                format!(
                    "Save original keeps every byte in {}. Open only loads known fields into memory. Saving that version later can omit newer fields.",
                    self.prefs.recordings.display()
                ),
            );
        }
        let wide = ui.available_width() >= 770.;
        let row_height = if wide {
            34.
        } else {
            68. + ui.spacing().item_spacing.y
        };
        egui::ScrollArea::vertical()
            .id_salt(("inbound", !self.exchange.query.trim().is_empty()))
            .max_height(260.)
            .show_rows(ui, row_height, entries.len(), |ui, rows| {
                for item in &entries[rows] {
                    ui.push_id((&item.id, item.kind.label()), |ui| {
                        let details = |ui: &mut Ui| {
                            badge(
                                ui,
                                item.kind.label(),
                                if item.kind == Content::Archive {
                                    pal.gold
                                } else {
                                    pal.trace
                                },
                            );
                            copy_id(ui, &item.id);
                            small(ui, format!("{} bytes", item.bytes));
                        };
                        if !wide {
                            ui.horizontal(details);
                        }
                        ui.horizontal(|ui| {
                            if wide {
                                details(ui);
                            }
                            if let Some(problem) = item.state.problem() {
                                let state = if item.state == Availability::OnlineOnly {
                                    "Online only"
                                } else {
                                    "Wrong size"
                                };
                                ui.colored_label(pal.gold, state).on_hover_text(problem);
                            } else if item.kind == Content::Archive {
                                if ui.add_enabled(idle, secondary("Open only")).clicked() {
                                    self.jobs.push(Job::Exchange(Request::Open(
                                        folder.clone(),
                                        item.id.clone(),
                                    )));
                                }
                                if ui.add_enabled(idle, secondary("Save original")).clicked() {
                                    self.jobs.push(Job::Exchange(Request::Import(
                                        folder.clone(),
                                        item.id.clone(),
                                        self.prefs.recordings.clone(),
                                    )));
                                }
                            } else if ui.add_enabled(idle, secondary("Read summary")).clicked() {
                                self.exchange.inspected = None;
                                self.jobs.push(Job::Exchange(Request::Inspect(
                                    folder.clone(),
                                    item.id.clone(),
                                )));
                            }
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(
                                        item.modified.as_deref().unwrap_or("Unknown date"),
                                    )
                                    .size(13.)
                                    .color(pal.muted),
                                )
                                .truncate(),
                            );
                        });
                    });
                }
            });
        if let Some((id, lines)) = &self.exchange.inspected {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                section(ui, "Verified summary");
                copy_id(ui, id);
            });
            for line in lines {
                small(ui, line);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_copy_can_be_found_and_read_on_the_second_device() {
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let mut app = Desktop::default();
        app.navigate(Page::Exchange);
        let root = source.path().to_owned();
        app.exchange.select_folder(root.clone());
        app.exchange.note = "Test note".into();
        let review = Request::Preview(app.snapshot(root.clone()), Content::Summary)
            .run()
            .unwrap();
        app.exchange_result(review);
        let item = app.exchange.preview.as_ref().unwrap().item.clone();
        assert_eq!(source.path().read_dir().unwrap().count(), 0);
        let sent = Request::Send(app.snapshot(root.clone()), item.clone())
            .run()
            .unwrap();
        app.exchange_result(sent);
        assert_eq!(app.exchange.last_copy.as_ref(), Some(&item));
        let copy = crate::sync_folder::SyncFolder::open(&root).unwrap();
        let destination = target.path().join(crate::sync_folder::FOLDER_NAME);
        std::fs::create_dir(&destination).unwrap();
        for entry in copy.path().read_dir().unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), destination.join(entry.file_name())).unwrap();
        }
        let stale = app.exchange.begin_check().unwrap().run().unwrap();
        app.exchange.select_folder(destination.clone());
        app.exchange_result(stale);
        assert!(app.exchange.last_copy.is_none() && app.exchange.inbox.is_none());
        let listed = app.exchange.begin_check().unwrap().run().unwrap();
        app.exchange_result(listed);
        let list = &app.exchange.inbox.as_ref().unwrap().items;
        let prefix = format!(" {} ", item.id[..8].to_ascii_uppercase());
        let found = &lookup(list, &prefix).unwrap()[0];
        assert_eq!(found.id, item.id);
        assert_eq!(lookup(list, &item.id).unwrap(), list.as_slice());
        let read = Request::Inspect(destination, found.id.clone())
            .run()
            .unwrap();
        app.exchange_result(read);
        assert!(
            app.exchange
                .inspected
                .as_ref()
                .unwrap()
                .1
                .join(" ")
                .contains("Test note")
        );
        app.exchange.query = prefix;
        app.exchange.forget();
        assert!(app.exchange.query.is_empty() && app.exchange.inspected.is_none());
        assert!(app.exchange.folder.is_none() && app.exchange.inbox.is_none());
    }

    #[test]
    fn incomplete_offline_copy_keeps_its_id_but_cannot_be_opened() {
        let fixture = tempfile::tempdir().unwrap();
        let sync = crate::sync_folder::SyncFolder::open(fixture.path()).unwrap();
        sync.create().unwrap();
        let id = "ac".repeat(32);
        let file = sync.path().join(format!("rustcapx-run-{id}.rustcapx.json"));
        std::fs::write(&file, []).unwrap();
        let (listing, exists) = folder::check(fixture.path()).unwrap();
        assert!(exists);
        let found = &lookup(&listing.items, &id).unwrap()[0];
        assert_eq!(found.state, Availability::WrongSize);
        assert!(
            Request::Open(fixture.path().to_owned(), found.id.clone())
                .run()
                .is_err()
        );
        assert_eq!(std::fs::metadata(&file).unwrap().len(), 0);
    }

    #[test]
    fn invalid_or_ambiguous_ids_never_select_a_file() {
        let item = |id: &str| Item {
            id: format!("{id:0<64}"),
            kind: Content::Archive,
            bytes: 42,
            state: Availability::OnlineOnly,
            modified: None,
        };
        let items = [item("deadbeefa"), item("deadbeefb")];
        assert_eq!(lookup(&items, "").unwrap(), &items);
        for input in [
            "deadbee",
            "deadbeef",
            "cafebabe",
            "../bad.file",
            "éééé",
            &"a".repeat(65),
        ] {
            assert!(lookup(&items, input).is_err(), "{input}");
        }
        assert_eq!(lookup(&items, "DEADBEEFB").unwrap(), &items[1..]);
        assert!(
            lookup(&items, "DEADBEEFB").unwrap()[0]
                .state
                .problem()
                .is_some()
        );
    }
}
