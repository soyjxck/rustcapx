//! Folder selection is only a proposal. Check the destination on request and
//! create RustCapX-Share only on explicit setup or the first approved export.
use super::*;
use crate::sync_folder::SyncFolder;
use std::path::Path;

#[derive(Default)]
pub(super) enum Status {
    #[default]
    Unchecked,
    Checked {
        exists: bool,
        at: String,
    },
    Written,
    Unavailable(String),
}

impl Status {
    pub(super) fn usable(&self) -> bool {
        matches!(self, Self::Checked { .. } | Self::Written)
    }
}

/// An empty listing can also mean the first copy has yet to create the folder.
pub(super) fn check(root: &Path) -> Result<(Listing, bool)> {
    anyhow::ensure!(root.is_absolute(), "Choose an absolute local folder path.");
    let list = sharing::list(root)?;
    let exists = !list.items.is_empty() || list.ignored > 0 || SyncFolder::open(root)?.exists()?;
    Ok((list, exists))
}

pub(super) fn create(root: &Path) -> Result<(Listing, bool)> {
    anyhow::ensure!(root.is_absolute(), "Choose an absolute local folder path.");
    SyncFolder::open(root)?.create()?;
    check(root)
}

const NO_ONEDRIVE: &str = "No local OneDrive path was supplied by the client. Choose its synced folder manually or use a local folder.";

/// Use only a path supplied by the installed client. Never guess from a profile
/// name, search drives or fall back to the current directory. This is a hint,
/// not proof of account ownership, connectivity or even an existing directory.
fn onedrive(
    get: impl Fn(&'static str) -> Option<std::ffi::OsString>,
) -> Result<PathBuf, &'static str> {
    ["OneDriveConsumer", "OneDrive"]
        .into_iter()
        .filter_map(get)
        .map(PathBuf::from)
        .find(|path| path.is_absolute() && path.file_name().is_some())
        .ok_or(NO_ONEDRIVE)
}

impl Desktop {
    pub(super) fn refresh_exchange(&mut self) {
        if self.page == Page::Exchange
            && self.can_exchange()
            && let Some(request) = self.exchange.begin_check()
        {
            self.jobs.push(Job::Exchange(request));
        }
    }

    fn create_exchange_folder(&mut self) {
        if self.page == Page::Exchange
            && self.can_exchange()
            && let Some(request) = self.exchange.begin_create()
        {
            self.jobs.push(Job::Exchange(request));
        }
    }

    fn suggest_onedrive(&mut self) {
        if !self.can_exchange() {
            return;
        }
        match onedrive(std::env::var_os) {
            Ok(path) => self.exchange.select_folder(path),
            Err(reason) => {
                self.exchange.forget();
                self.fail(anyhow::anyhow!(self.prefs.language.text(reason)));
            }
        }
    }

    fn choose_exchange_folder(&mut self, cx: &mut Context<Self>) {
        if !self.can_exchange() {
            return;
        }
        self.pick(crate::platform::Pick::Folder, cx, |app, path| {
            app.exchange.select_folder(path);
        });
    }

    fn exchange_folder_controls(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let idle = self.can_exchange();
        let mut actions = row().flex_wrap();
        #[cfg(windows)]
        {
            actions = actions
                .child(button(
                    "exchange-onedrive",
                    lang.text("Use OneDrive"),
                    false,
                    idle,
                    cx,
                    Self::suggest_onedrive,
                ))
                .child(button_with_context(
                    "exchange-browse",
                    lang.text("Choose synced or local folder…"),
                    false,
                    idle,
                    cx,
                    Self::choose_exchange_folder,
                ));
        }
        if self.exchange.folder.is_some() {
            actions = actions.child(button(
                "exchange-forget", lang.text("Forget folder"), false, idle, cx,
                |app| {
                    if app.can_exchange() {
                        app.exchange.forget();
                        app.inform(app.prefs.language.text("Cleared this session’s path, preview, IDs and list. Existing files stay in place."));
                    }
                },
            ));
        }
        actions
    }

    pub(super) fn exchange_folder(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let idle = self.can_exchange();
        let mut header = row()
            .flex_wrap()
            .child(heading(lang.text("Personal cloud"), p))
            .child(label(lang.text("Manual · this session"), 13., p.muted));
        if self.live.busy() {
            header = header.child(label(
                lang.text("Paused during capture or replay"),
                13.,
                p.gold,
            ));
        }
        let mut panel = card(p)
            .child(header)
            .child(label(
                lang.text("Choose your sync app’s local folder or an offline folder. Anyone with access can read copies. RustCapX never signs in, watches folders or confirms cloud delivery."),
                13., p.muted,
            ))
            .child(self.exchange_folder_controls(cx))
            .child(row().child(fold(
                "exchange-setup",
                lang.text("Set up another computer or work offline"),
                self.exchange.show_setup,
                cx,
                |app| app.exchange.show_setup = !app.exchange.show_setup,
            )));
        if self.exchange.show_setup {
            let mut help = col().gap(px(6.)).p(px(12.)).rounded_md().bg(p.tile);
            #[cfg(windows)]
            {
                help = help.child(label(
                    lang.text("Use OneDrive suggests the local path supplied by %OneDriveConsumer% or %OneDrive%. Verify the account and path before continuing."),
                    13., p.text,
                ));
            }
            for line in [
                "On the first computer, check the destination and preview one run. You can create RustCapX-Share empty or with the first copy. Your sync app controls permissions and transfer.",
                "On another computer, choose the same synced parent or RustCapX-Share itself. Keep it available offline, refresh the list and paste the record ID. The ID grants no access.",
                "For a previous RustCap inbox, choose RustCap-Share itself. This keeps its original filenames and summary format.",
                "For offline use, choose an unsynced local folder and copy RustCapX-Share yourself. Avoid virtual drives that fetch files on read. Only Windows reports supported online-only files.",
            ] {
                help = help.child(label(lang.text(line), 13., p.text));
            }
            panel = panel.child(help);
        }
        let Some(root) = &self.exchange.folder else {
            return panel;
        };
        let destination = SyncFolder::destination(root);
        panel = panel.child(label(destination.display().to_string(), 14., p.text));
        let title = if self.exchange.status.usable() {
            lang.text("Refresh list")
        } else {
            lang.text("Check folder & list")
        };
        let mut actions = row().flex_wrap().child(button(
            "exchange-check",
            title,
            true,
            idle,
            cx,
            Self::refresh_exchange,
        ));
        match &self.exchange.status {
            Status::Unchecked => {
                actions = actions.child(label(
                    lang.text("Check the account, path and permissions. Listing reads names, dates and sizes only."),
                    13., p.muted,
                ));
            }
            Status::Checked { exists, at } => {
                if *exists {
                    actions = actions.child(label(lang.text("Found locally"), 13., p.green));
                } else {
                    actions = actions
                        .child(label(lang.text("New folder"), 13., p.muted))
                        .child(button(
                            "exchange-create",
                            lang.text("Create empty folder"),
                            false,
                            idle,
                            cx,
                            Self::create_exchange_folder,
                        ));
                }
                actions = actions.child(label(
                    lang.message("Last checked {}", [at.clone()]),
                    13.,
                    p.muted,
                ));
            }
            Status::Written => {
                actions = actions.child(label(
                    lang.text("Local copy confirmed. Refresh to see current files."),
                    13.,
                    p.green,
                ));
            }
            Status::Unavailable(_) => {
                actions = actions.child(label(lang.text("Unavailable"), 13., p.gold));
            }
        }
        panel = panel.child(actions);
        match &self.exchange.status {
            Status::Unavailable(reason) => {
                panel = panel
                    .child(label(reason, 13., p.gold))
                    .child(label(
                        lang.text("Check the selected location and offline availability, then retry or choose another folder."),
                        13., p.muted,
                    ));
            }
            Status::Checked { exists: false, .. } => {
                panel = panel.child(label(
                    lang.text(
                        "Create the empty folder now or wait until the first approved write.",
                    ),
                    13.,
                    p.muted,
                ));
            }
            _ => {}
        }
        if let Some(item) = &self.exchange.last_copy {
            panel = panel.child(
                row()
                    .flex_wrap()
                    .child(label(
                        lang.message(
                            "Last saved {} · {} bytes",
                            [
                                lang.text(item.kind.label()).to_owned(),
                                item.bytes.to_string(),
                            ],
                        ),
                        13.,
                        p.muted,
                    ))
                    .child(inbox::copy_id("exchange-saved-id", &item.id, lang, cx)),
            );
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn onedrive_is_an_explicit_suggestion_without_io_or_guessed_fallbacks() {
        let root = tempfile::tempdir().unwrap();
        let personal = root.path().join("Personal");
        let other = root.path().join("Other");
        let chosen = onedrive(|name| match name {
            "OneDriveConsumer" => Some(personal.clone().into_os_string()),
            "OneDrive" => Some(other.clone().into_os_string()),
            _ => panic!("Unexpected variable {name}"),
        })
        .unwrap();
        assert_eq!(chosen, personal);
        assert!(!chosen.exists());
        assert_eq!(
            onedrive(|name| (name == "OneDrive").then(|| other.clone().into_os_string())).unwrap(),
            other
        );
        assert!(onedrive(|_| None).is_err());
        assert!(onedrive(|_| Some("relative".into())).is_err());
        assert!(check(&chosen).is_err());
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn setup_rechecks_the_destination_and_never_replaces_a_conflicting_file() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join(crate::sync_folder::FOLDER_NAME);
        let mut app = Desktop::default();
        app.exchange.select_folder(fixture.path().to_owned());
        let listed = app.exchange.begin_check().unwrap().run().unwrap();
        app.exchange_result(listed);
        app.exchange.update(true);
        app.exchange.approved = true;
        let pending = app.exchange.begin_create().unwrap();
        assert!(!app.exchange.approved);
        std::fs::write(&path, b"keep").unwrap();
        app.exchange_result(pending.run().unwrap());
        assert!(matches!(app.exchange.status, Status::Unavailable(_)));
        assert!(app.exchange.inbox.is_none());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep");
    }

    #[test]
    fn checking_is_read_only_and_refresh_recovers_from_an_unavailable_root() {
        let root = tempfile::tempdir().unwrap();
        let picked = root.path().join("Offline");
        let mut app = Desktop::default();
        app.exchange.select_folder(picked.clone());
        let check = |app: &mut Desktop| {
            let result = app.exchange.begin_check().unwrap().run().unwrap();
            app.exchange_result(result);
        };
        assert!(app.exchange.begin_create().is_none());
        check(&mut app);
        assert!(matches!(app.exchange.status, Status::Unavailable(_)));
        assert!(app.exchange.begin_create().is_none());
        assert!(!picked.exists());
        std::fs::create_dir(&picked).unwrap();
        std::fs::write(picked.join("unrelated.txt"), b"private").unwrap();
        check(&mut app);
        assert!(matches!(
            app.exchange.status,
            Status::Checked { exists: false, .. }
        ));
        assert_eq!(app.exchange.inbox.as_ref().unwrap().ignored, 0);
        let dedicated = picked.join(crate::sync_folder::FOLDER_NAME);
        assert!(!dedicated.exists());
        let setup = app.exchange.begin_create().unwrap();
        assert!(!dedicated.exists());
        app.exchange_result(setup.run().unwrap());
        assert!(app.exchange.begin_create().is_none());
        assert_eq!(dedicated.read_dir().unwrap().count(), 0);
        app.exchange.select_folder(dedicated.clone());
        check(&mut app);
        assert!(matches!(
            app.exchange.status,
            Status::Checked { exists: true, .. }
        ));
        assert_eq!(app.exchange.inbox.as_ref().unwrap().path, dedicated);
        assert_eq!(dedicated.read_dir().unwrap().count(), 0);
    }
}
