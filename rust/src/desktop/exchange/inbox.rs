//! Look up IDs in the last explicit listing, without opening any files.
//! Only complete IDs from that listing reach the existing verification worker.
use super::*;
use crate::desktop::list;
use crate::sync_folder::{MIN_DIGITS, State as Availability};
use gpui::{ClipboardItem, ClipboardKind, ElementId, Stateful};

struct RecordId(String);

impl Render for RecordId {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = colors(cx);
        label(&self.0, 13., p.text)
            .p(px(8.))
            .bg(p.panel)
            .rounded_md()
            .border_1()
            .border_color(p.border)
    }
}

pub(super) fn copy_id(
    scope: impl Into<ElementId>,
    id: &str,
    lang: Language,
    cx: &mut Context<Desktop>,
) -> Stateful<Div> {
    copy_id_at(scope, id, lang, true, cx)
}

fn copy_id_at(
    scope: impl Into<ElementId>,
    id: &str,
    lang: Language,
    tab_stop: bool,
    cx: &mut Context<Desktop>,
) -> Stateful<Div> {
    let p = colors(cx);
    let tooltip = id.to_owned();
    let value = id.to_owned();
    row()
        .id(scope)
        .child(
            label(id.get(..12).unwrap_or(id), 13., p.text)
                .id("prefix")
                .tooltip(move |_, cx| cx.new(|_| RecordId(tooltip.clone())).into()),
        )
        .child(
            button_with_context(
                "copy",
                lang.text("Copy ID"),
                false,
                true,
                cx,
                move |app, cx| {
                    cx.write_clipboard(
                        ClipboardKind::Standard,
                        ClipboardItem::new_string(value.clone()),
                    );
                    app.inform(lang.text("Copied the full record ID."));
                },
            )
            .aria_label(lang.message("Copy full record ID {}", [id.to_owned()]))
            .tab_stop(tab_stop),
        )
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

const ROW_HEIGHT: f32 = 80.;

impl State {
    fn filter_inbox(&mut self, value: String) {
        self.query = value.chars().take(128).collect();
        self.inspected = None;
    }
}

impl Desktop {
    fn receive_shared(&mut self, item: &Item, save_original: bool) {
        if self.page != Page::Exchange || !self.can_exchange() || item.state.problem().is_some() {
            return;
        }
        let (Some(list), Some(folder)) = (&self.exchange.inbox, &self.exchange.folder) else {
            return;
        };
        // The field may contain a prefix. Only submit the full ID of a currently listed match.
        if !lookup(&list.items, &self.exchange.query).is_ok_and(|matches| matches.contains(item)) {
            return;
        }
        let folder = folder.clone();
        let id = item.id.clone();
        let request = match item.kind {
            Content::Summary => {
                self.exchange.inspected = None;
                Request::Inspect(folder, id)
            }
            Content::Archive if save_original => {
                Request::Import(folder, id, self.prefs.recordings.clone())
            }
            Content::Archive => Request::Open(folder, id),
        };
        self.jobs.push(Job::Exchange(request));
    }

    /// Only the row that the keyboard is at has tab stops, so Tab leaves a long list.
    fn exchange_entry(
        &self,
        index: usize,
        item: &Item,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.prefs.language;
        let p = colors(cx);
        let idle = self.can_exchange();
        let archive = item.kind == Content::Archive;
        let details = row()
            .child(label(
                lang.text(item.kind.label()),
                14.,
                if archive { p.gold } else { p.green },
            ))
            .child(copy_id_at(
                ("exchange-copy-id", index),
                &item.id,
                lang,
                active,
                cx,
            ))
            .child(label(
                lang.message("{} bytes", [item.bytes.to_string()]),
                13.,
                p.muted,
            ));
        let mut actions = row().w_full();
        match item.state {
            Availability::OnlineOnly => {
                actions = actions.child(label(lang.text("Online only"), 13., p.gold));
            }
            Availability::WrongSize => {
                actions = actions.child(label(lang.text("Wrong size"), 13., p.gold));
            }
            Availability::Local => {
                let open = item.clone();
                let read = if archive {
                    lang.text("Open only")
                } else {
                    lang.text("Read summary")
                };
                actions = actions.child(
                    button(
                        ("exchange-read", index),
                        read,
                        false,
                        idle,
                        cx,
                        move |app| app.receive_shared(&open, false),
                    )
                    .tab_stop(active),
                );
                if archive {
                    let save = item.clone();
                    actions = actions.child(
                        button(
                            ("exchange-import", index),
                            lang.text("Save original"),
                            false,
                            idle,
                            cx,
                            move |app| app.receive_shared(&save, true),
                        )
                        .tab_stop(active),
                    );
                }
            }
        }
        actions = actions.child(
            label(
                item.modified
                    .as_deref()
                    .unwrap_or(lang.text("Unknown date")),
                13.,
                p.muted,
            )
            .flex_1()
            .min_w_0()
            .truncate(),
        );
        col()
            .id(("exchange-entry", index))
            .aria_label(format!("{} {}", lang.text(item.kind.label()), item.id))
            .w_full()
            .h(px(ROW_HEIGHT))
            .justify_center()
            .gap(px(4.))
            .border_b_1()
            .border_color(p.border)
            .child(details)
            .child(actions)
    }

    pub(super) fn exchange_inbox(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let idle = self.can_exchange();
        let folder = self.exchange.folder.is_some();
        let mut panel = card(p)
            .child(row().flex_wrap()
                .child(heading(lang.text("Find a record"), p))
                .child(button(
                    "exchange-refresh", lang.text("Refresh list"), false, idle && folder, cx, Self::refresh_exchange,
                )))
            .child(label(
                lang.text("Open only trusted copies. RustCapX checks the contents against the ID when you open a file. Anyone can generate an ID."),
                13., p.muted,
            ));
        if !folder {
            return panel.child(label(
                lang.text("Choose a folder above to list its copies and search them by record ID."),
                13.,
                p.muted,
            ));
        }
        // Typing only filters the list, so it may go on while a file is read or a capture runs.
        let mut filter = row().w_full().flex_wrap().child(
            input(
                "exchange-query",
                self.exchange.query.clone(),
                lang.text("Paste a record ID or its first 8+ characters"),
                cx,
                |app, value| {
                    if app.page == Page::Exchange && app.exchange.folder.is_some() {
                        app.exchange.filter_inbox(value);
                    }
                },
            )
            .flex_1()
            .min_w(px(160.))
            .max_w(px(575.)),
        );
        if !self.exchange.query.is_empty() {
            filter = filter.child(button(
                "exchange-clear",
                lang.text("Clear"),
                false,
                true,
                cx,
                |app| {
                    app.exchange.filter_inbox(String::new());
                },
            ));
        }
        panel = panel.child(filter);
        let Some(listing) = &self.exchange.inbox else {
            return panel.child(label(
                lang.text("Check the folder or refresh to load a local snapshot."),
                13.,
                p.muted,
            ));
        };
        let count = |state| listing.items.iter().filter(|i| i.state == state).count();
        let local = count(Availability::Local);
        let online = count(Availability::OnlineOnly);
        let wrong = listing.items.len() - local - online;
        panel = panel.child(label(
            lang.message(
                "{} local   ·   {} online only   ·   {} wrong size   ·   {} skipped",
                [local, online, wrong, listing.ignored].map(|n| n.to_string()),
            ),
            13.,
            p.muted,
        ));
        if listing.ignored > 0 {
            panel = panel.child(label(
                lang.text("Skipped entries include unrelated names, links and conflict copies. RustCapX leaves them in place."),
                13., p.muted,
            ));
        }
        for (total, state) in [
            (online, Availability::OnlineOnly),
            (wrong, Availability::WrongSize),
        ] {
            if total > 0
                && let Some(reason) = state.problem()
            {
                panel = panel.child(label(lang.text(reason), 13., p.gold));
            }
        }
        let entries = match lookup(&listing.items, &self.exchange.query) {
            Ok(items) => items,
            Err(reason) => return panel.child(label(lang.text(reason), 13., p.gold)),
        };
        if entries.is_empty() {
            return panel.child(label(
                lang.text("No copies found. After your sync app finishes, refresh this list."),
                13.,
                p.muted,
            ));
        }
        if entries.iter().any(|item| item.kind == Content::Archive) {
            panel = panel.child(label(
                lang.message(
                    "Save original keeps every byte in {}. Open only loads known fields into memory. Saving that version later can omit newer fields.",
                    [self.prefs.recordings.display().to_string()]
                ),
                13., p.muted,
            ));
        }
        // A non-empty filter always resolves to one exact match or an error.
        if let [item] = entries {
            panel = panel.child(self.exchange_entry(0, item, true, cx));
        } else {
            panel = panel.child(
                list::list(
                    "exchange-inbox",
                    lang.text("Shared copies"),
                    entries.len(),
                    (ROW_HEIGHT, 4),
                    cx,
                    |app, index, active, cx| {
                        let item = app.exchange.inbox.as_ref()?.items.get(index)?;
                        Some(app.exchange_entry(index, item, active, cx))
                    },
                )
                .on_key("enter", |app, index| {
                    let items = app.exchange.inbox.as_ref().map(|listing| &listing.items);
                    if let Some(item) = items.and_then(|items| items.get(index)).cloned() {
                        app.receive_shared(&item, false);
                    }
                }),
            );
        }
        if let Some((id, lines)) = &self.exchange.inspected {
            let mut summary = col().gap(px(6.)).p(px(12.)).rounded_md().bg(p.tile).child(
                row()
                    .flex_wrap()
                    .child(heading(lang.text("Verified summary"), p))
                    .child(copy_id("exchange-verified-id", id, lang, cx)),
            );
            for line in lines {
                summary = summary.child(label(line, 13., p.text));
            }
            panel = panel.child(summary);
        }
        panel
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
    fn stale_or_unavailable_rows_cannot_queue_a_read() {
        let mut app = Desktop::default();
        app.navigate(Page::Exchange);
        let folder = PathBuf::from("inbox");
        app.exchange.select_folder(folder.clone());
        let local = Item {
            id: "ab".repeat(32),
            kind: Content::Archive,
            bytes: 42,
            state: Availability::Local,
            modified: None,
        };
        let online = Item {
            id: "cd".repeat(32),
            state: Availability::OnlineOnly,
            ..local.clone()
        };
        app.exchange.inbox = Some(Listing {
            path: folder,
            items: vec![local.clone(), online.clone()],
            ignored: 0,
        });
        app.exchange.inspected = Some(("prior".into(), vec![]));
        app.exchange.filter_inbox(online.id[..8].into());
        assert!(app.exchange.inspected.is_none());
        app.receive_shared(&local, false);
        app.receive_shared(&online, false);
        assert!(!app.jobs.busy());
        app.exchange.filter_inbox(local.id[..8].into());
        app.receive_shared(&local, false);
        assert!(app.jobs.editing());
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
