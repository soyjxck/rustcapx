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

/// Use only a path supplied by the installed client. Never guess from a profile
/// name, search drives or fall back to the current directory. This is a hint,
/// not proof of account ownership, connectivity or even an existing directory.
#[cfg(any(windows, test))]
fn onedrive(get: impl Fn(&'static str) -> Option<std::ffi::OsString>) -> Result<PathBuf> {
    ["OneDriveConsumer", "OneDrive"]
        .into_iter()
        .filter_map(get)
        .map(PathBuf::from)
        .find(|path| path.is_absolute() && path.file_name().is_some())
        .ok_or_else(|| anyhow::anyhow!(
            "No local OneDrive path was supplied by the client. Choose its synced folder manually or use a local folder."
        ))
}

impl Desktop {
    pub(super) fn exchange_folder(&mut self, ui: &mut Ui) {
        let pal = colors(ui);
        let idle = self.can_exchange();
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section(ui, "Personal cloud");
            badge(ui, "Manual · this session", pal.neutral);
            if self.live.busy() {
                badge(ui, "Paused during capture or replay", pal.gold);
            }
        });
        small(
            ui,
            "Choose your sync app’s local folder or an offline folder. Anyone with access can read copies. RustCapX never signs in, watches folders or confirms cloud delivery.",
        );
        ui.horizontal_wrapped(|ui| {
            #[cfg(windows)]
            {
                if ui.add_enabled(idle, secondary("Use OneDrive"))
                    .on_hover_text("Suggest %OneDriveConsumer% or %OneDrive% from the installed client. Check the account and path before continuing.")
                    .clicked()
                {
                    match onedrive(std::env::var_os) {
                        Ok(path) => self.exchange.select_folder(path),
                        Err(error) => {
                            self.exchange.forget();
                            self.fail(error);
                        }
                    }
                }
                if ui.add_enabled(idle, secondary("Choose synced or local folder…")).clicked() {
                    match self.picker(crate::platform::select_folder) {
                        Ok(Some(path)) => self.exchange.select_folder(path),
                        Ok(None) => {}
                        Err(error) => self.fail(error),
                    }
                }
            }
            #[cfg(not(windows))]
            {
                ui.add_enabled(idle, field(&mut self.exchange.manual_path)
                    .hint_text("Absolute path to a local or synced folder")
                    .desired_width(330.));
                if ui.add_enabled(idle && !self.exchange.manual_path.is_empty(), secondary("Use folder")).clicked() {
                    let path = PathBuf::from(&self.exchange.manual_path);
                    self.exchange.select_folder(path);
                }
            }
            if self.exchange.folder.is_some() && ui.add_enabled(idle, secondary("Forget folder")).on_hover_text("Clear this session’s path, preview, IDs and list. Existing files stay in place.").clicked() {
                self.exchange.forget();
            }
        });
        ui.collapsing("Set up another computer or work offline", |ui| {
            small(ui, "On the first computer, check the destination and preview one run. You can create RustCapX-Share empty or with the first copy. Your sync app controls permissions and transfer.");
            small(ui, "On another computer, choose the same synced parent or RustCapX-Share itself. Keep it available offline, refresh the list and paste the record ID. The ID grants no access.");
            small(ui, "For a previous RustCap inbox, choose RustCap-Share itself. This keeps its original filenames and summary format.");
            small(ui, "For offline use, choose an unsynced local folder and copy RustCapX-Share yourself. Avoid virtual drives that fetch files on read. Only Windows reports supported online-only files.");
        });
        let Some(root) = &self.exchange.folder else {
            return;
        };
        let destination = SyncFolder::destination(root);
        ui.separator();
        ui.label(
            egui::RichText::new(destination.display().to_string())
                .monospace()
                .strong(),
        );
        let mut refresh = false;
        let mut create = false;
        ui.horizontal_wrapped(|ui| {
            let label = if self.exchange.status.usable() { "Refresh list" } else { "Check folder & list" };
            refresh = ui.add_enabled(idle, action(ui, label)).clicked();
            match &self.exchange.status {
                Status::Unchecked => {
                    small(ui, "Check the account, path and permissions. Listing reads names, dates and sizes only.");
                }
                Status::Checked { exists, at } => {
                    if *exists {
                        badge(ui, "Found locally", pal.trace);
                    } else {
                        badge(ui, "New folder", pal.neutral);
                        create = ui.add_enabled(idle, secondary("Create empty folder"))
                            .on_hover_text("Create only RustCapX-Share. You can also wait until the first approved write.")
                            .clicked();
                    }
                    small(ui, format!("Last checked {at}"));
                }
                Status::Written => { small(ui, "Local copy confirmed. Refresh to see current files."); }
                Status::Unavailable(_) => badge(ui, "Unavailable", pal.gold),
            }
        });
        if let Status::Unavailable(reason) = &self.exchange.status {
            ui.colored_label(pal.gold, reason);
            small(
                ui,
                "Check the selected location and offline availability, then retry or choose another folder.",
            );
        }
        if refresh && let Some(request) = self.exchange.begin_check() {
            self.jobs.push(Job::Exchange(request));
        }
        if create && let Some(request) = self.exchange.begin_create() {
            self.jobs.push(Job::Exchange(request));
        }
        if let Some(item) = &self.exchange.last_copy {
            ui.horizontal_wrapped(|ui| {
                small(
                    ui,
                    format!("Last saved {} · {} bytes", item.kind.label(), item.bytes),
                );
                inbox::copy_id(ui, &item.id);
            });
        }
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
