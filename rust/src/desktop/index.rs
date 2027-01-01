//! Metadata-only record browser. The background job lists names in modification
//! order. Filtering and sorting only run when names or controls change.
use super::{records::format_path, theme::*};
use crate::storage::{self, Listing};
use anyhow::Result;
use egui::{Label, ScrollArea, Ui};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) const MAX_BATCH: usize = 32;
const INTERVAL: Duration = Duration::from_secs(5);

/// None in the index means the current save folder. A different root is
/// session-only, and Up can never leave the root chosen in the picker.
struct Location {
    root: PathBuf,
    folder: PathBuf,
}

pub(super) struct Request {
    generation: u64,
    root: Option<PathBuf>,
    folder: PathBuf,
}

pub(super) struct Response {
    generation: u64,
    folder: PathBuf,
    listing: Result<Listing>,
}

impl Request {
    pub fn run(self) -> Response {
        let root = self.root.as_deref().unwrap_or(&self.folder);
        let listing = storage::browse(root, &self.folder).or_else(|error| {
            // The save folder is created on the first save. A missing folder
            // chosen for browsing, on the other hand, needs a visible error.
            if self.root.is_none()
                && error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                Ok(Listing::default())
            } else {
                Err(error)
            }
        });
        Response {
            generation: self.generation,
            folder: self.folder,
            listing,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Scan {
    #[default]
    Unlisted,
    Updating,
    Listed,
    Failed,
}

#[derive(Default)]
pub(super) struct Index {
    location: Option<Location>,
    generation: u64,
    scan: Scan,
    listing: Listing,
    names: Vec<String>,
    matched: Vec<usize>,
    filter: String,
    alphabetical: bool,
    marked: Vec<PathBuf>,
    watch: bool,
    last_scan: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Actions {
    pub refresh: bool,
    pub open: Vec<PathBuf>,
}

impl Index {
    /// Forget marks and stop polling when the user chooses a different directory.
    pub fn clear(&mut self) {
        *self = Self {
            generation: self.generation,
            ..Self::default()
        };
    }

    pub fn folder<'a>(&'a self, save: &'a Path) -> &'a Path {
        self.location.as_ref().map_or(save, |l| &l.folder)
    }

    pub fn browse(&mut self, root: PathBuf) {
        self.clear();
        self.location = Some(Location {
            folder: root.clone(),
            root,
        });
    }

    fn enter(&mut self, save: &Path, folder: PathBuf) -> bool {
        if self.at_depth_limit()
            || folder.parent() != Some(self.folder(save))
            || !self.listing.folders.contains(&folder)
        {
            return false;
        }
        let root = self.location.as_ref().map_or(save, |l| &l.root).to_owned();
        self.clear();
        self.location = Some(Location { root, folder });
        true
    }

    fn at_depth_limit(&self) -> bool {
        self.location.as_ref().is_some_and(|l| {
            l.folder
                .strip_prefix(&l.root)
                .is_ok_and(|p| p.components().count() >= storage::MAX_BROWSE_DEPTH)
        })
    }

    fn can_go_up(&self) -> bool {
        self.location.as_ref().is_some_and(|l| l.root != l.folder)
    }

    fn up(&mut self, save: &Path) {
        if !self.can_go_up() {
            return;
        }
        let mut location = self.location.take().unwrap();
        location.folder.pop();
        self.clear();
        if location.folder != save || location.root != save {
            self.location = Some(location);
        }
    }

    pub fn start(&mut self, save: &Path) -> Request {
        self.generation = self.generation.wrapping_add(1);
        self.scan = Scan::Updating;
        self.last_scan = Some(Instant::now());
        Request {
            generation: self.generation,
            folder: self.folder(save).to_owned(),
            root: self.location.as_ref().map(|l| l.root.clone()),
        }
    }

    pub fn accept(&mut self, save: &Path, response: Response) -> Result<()> {
        // A path check alone misses a second refresh, or A → B → A.
        if self.scan != Scan::Updating
            || response.generation != self.generation
            || response.folder != self.folder(save)
        {
            return Ok(());
        }
        match response.listing {
            Ok(listing) => {
                self.replace(listing);
                Ok(())
            }
            Err(error) => {
                self.failed();
                Err(error)
            }
        }
    }

    fn failed(&mut self) {
        self.replace(Listing::default());
        self.scan = Scan::Failed;
        self.watch = false;
    }

    fn replace(&mut self, listing: Listing) {
        self.scan = Scan::Listed;
        self.last_scan = Some(Instant::now());
        let unchanged = listing.files == self.listing.files;
        self.listing = listing;
        if unchanged {
            return;
        }
        let files = &self.listing.files;
        self.marked.retain(|path| files.contains(path));
        self.names = files
            .iter()
            .map(|p| format_path(p).to_lowercase())
            .collect();
        self.filter_names();
    }

    fn filter_names(&mut self) {
        let needle = self.filter.trim().to_lowercase();
        self.matched.clear();
        self.matched.extend(
            self.names
                .iter()
                .enumerate()
                .filter(|(_, name)| needle.is_empty() || name.contains(&needle))
                .map(|(i, _)| i),
        );
        if self.alphabetical {
            self.matched
                .sort_by(|&a, &b| self.names[a].cmp(&self.names[b]));
        }
    }

    fn mark(&mut self, path: &Path, enabled: bool) {
        if !enabled {
            self.marked.retain(|p| p != path);
        } else if self.marked.len() < MAX_BATCH && !self.marked.iter().any(|p| p == path) {
            self.marked.push(path.to_owned());
        }
    }

    /// Only called on the visible library page. Never queue scans while recording.
    fn next_scan(&self, idle: bool, now: Instant) -> Option<Duration> {
        (self.watch && idle).then(|| {
            self.last_scan.map_or(Duration::ZERO, |t| {
                INTERVAL.saturating_sub(now.saturating_duration_since(t))
            })
        })
    }

    fn navigation(&mut self, ui: &mut Ui, idle: bool, save: &Path) -> bool {
        let mut changed = false;
        if self.location.is_some() {
            ui.horizontal_wrapped(|ui| {
                if self.can_go_up() && ui.add_enabled(idle, secondary("Up one level")).clicked() {
                    self.up(save);
                    changed = true;
                }
                if ui
                    .add_enabled(idle, secondary("Back to save folder"))
                    .clicked()
                {
                    self.clear();
                    changed = true;
                }
            });
        }
        let folders = &self.listing.folders;
        if folders.is_empty() {
            return changed;
        }
        if self.at_depth_limit() {
            small(ui, "Choose Browse to start from a deeper folder.");
            return false;
        }
        let mut child = None;
        let omitted = self.listing.omitted_folders;
        egui::CollapsingHeader::new(format!("Subfolders ({})", folders.len() + omitted))
            .id_salt("subfolders")
            .default_open(true)
            .show(ui, |ui| {
                if omitted > 0 {
                    small(
                        ui,
                        format!(
                            "Showing the first {} folders by name. Use Browse to choose another.",
                            folders.len()
                        ),
                    );
                }
                ScrollArea::vertical()
                    .id_salt(("folders", self.folder(save)))
                    .max_height(112.)
                    .show_rows(ui, 28., folders.len(), |ui, range| {
                        for path in &folders[range] {
                            ui.push_id(path, |ui| {
                                let name = path.file_name().unwrap_or_default().to_string_lossy();
                                if ui
                                    .add_enabled(idle, egui::Button::new(name.as_ref()).truncate())
                                    .on_hover_text(path.display().to_string())
                                    .clicked()
                                {
                                    child = Some(path.clone());
                                }
                            });
                        }
                    });
            });
        child.is_some_and(|folder| self.enter(save, folder))
    }

    pub fn show(&mut self, ui: &mut Ui, idle: bool, save: &Path) -> Actions {
        let mut actions = Actions::default();
        if self.navigation(ui, idle, save) {
            actions.refresh = true;
            return actions;
        }
        let previous = self.alphabetical;
        let mut edited = false;
        ui.horizontal_wrapped(|ui| {
            edited = ui.add(field(&mut self.filter)
                .desired_width(196.).hint_text("Filter by filename")).changed();
            if option(ui, "Newest", !self.alphabetical).clicked() {
                self.alphabetical = false;
            }
            if option(ui, "A–Z", self.alphabetical).clicked() {
                self.alphabetical = true;
            }
            actions.refresh = ui.add_enabled(idle, secondary("Refresh")).clicked();
            ui.checkbox(&mut self.watch, "Auto-refresh").on_hover_text(
                "List filenames every five seconds while this page is open and idle. No records open automatically."
            );
        });
        if previous != self.alphabetical || edited {
            self.filter_names();
        }
        if let Some(delay) = self.next_scan(idle, Instant::now()) {
            if delay.is_zero() {
                actions.refresh = true;
            } else {
                ui.ctx().request_repaint_after(delay);
            }
        }
        if !self.listing.files.is_empty() {
            if self.listing.omitted_files > 0 {
                small(
                    ui,
                    format!(
                        "Showing the newest {} files. {} older files are available through Open file.",
                        self.listing.files.len(),
                        self.listing.omitted_files
                    ),
                );
            }
            ui.horizontal_wrapped(|ui| {
                small(
                    ui,
                    format!(
                        "{} of {} files",
                        self.matched.len(),
                        self.listing.files.len()
                    ),
                );
                if self.marked.is_empty() {
                    small(ui, format!("Select up to {MAX_BATCH} to open together."));
                } else {
                    let label = format!("Open selected ({})", self.marked.len());
                    if ui
                        .add(action(ui, &label))
                        .on_hover_text(
                            "Open in selection order, including checked files outside this filter.",
                        )
                        .clicked()
                    {
                        actions.open = std::mem::take(&mut self.marked);
                    }
                    if ui.button("Clear selection").clicked() {
                        self.marked.clear();
                    }
                }
            });
        }
        if self.matched.is_empty() {
            self.empty_list(ui);
            return actions;
        }
        ScrollArea::vertical()
            .id_salt(("files", self.folder(save)))
            .max_height(330.)
            .show_rows(ui, 30., self.matched.len(), |ui, range| {
                for row in range {
                    let path = self.listing.files[self.matched[row]].clone();
                    ui.push_id(&path, |ui| {
                        ui.horizontal(|ui| {
                            let mut checked = self.marked.contains(&path);
                            let available = checked || self.marked.len() < MAX_BATCH;
                            if ui
                                .add_enabled(available, egui::Checkbox::without_text(&mut checked))
                                .on_hover_text("Select for opening")
                                .changed()
                            {
                                self.mark(&path, checked);
                            }
                            if ui.button("Open").clicked() {
                                actions.open.push(path.clone());
                            }
                            ui.add(Label::new(format_path(&path)).truncate())
                                .on_hover_text(path.display().to_string());
                        });
                    });
                }
            });
        actions
    }

    fn empty_list(&mut self, ui: &mut Ui) {
        let filtered = !self.listing.files.is_empty();
        let (title, message) = if filtered {
            ("No matches", "Try a shorter filename or clear the filter.")
        } else {
            match self.scan {
                Scan::Unlisted => (
                    "Recordings",
                    "Choose Refresh to list captures from this folder.",
                ),
                Scan::Updating => ("Reading folder…", "Looking for compatible recordings."),
                Scan::Failed => (
                    "Folder unavailable",
                    "Check the folder path or choose another folder, then refresh.",
                ),
                Scan::Listed => (
                    "No recordings in this folder",
                    "Choose a folder with CSV or JSON recordings.",
                ),
            }
        };
        ui.add_space(10.);
        egui::Frame::new()
            .inner_margin(18.)
            .corner_radius(8)
            .fill(colors(ui).base)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    folder_mark(ui);
                    section(ui, title);
                    small(ui, message);
                    if filtered && ui.add(secondary("Clear filter")).clicked() {
                        self.filter.clear();
                        self.filter_names();
                    }
                });
            });
    }
}

fn folder_mark(ui: &mut Ui) {
    let pal = colors(ui);
    use egui::{Rect, Sense, Shape, Stroke, StrokeKind, vec2};
    let (slot, _) = ui.allocate_exact_size(vec2(52., 44.), Sense::hover());
    let top = slot.min;
    let p = ui.painter();
    let tab = Rect::from_min_size(top + vec2(3., 3.), vec2(19., 14.));
    let body = Rect::from_min_size(top + vec2(3., 9.), vec2(46., 31.));
    p.rect_filled(tab, 3., pal.neutral.gamma_multiply(0.48));
    p.rect(
        body,
        5.,
        pal.panel,
        Stroke::new(1.4_f32, pal.neutral),
        StrokeKind::Inside,
    );
    let line = [
        (10., 26.),
        (17., 26.),
        (21., 20.),
        (26., 32.),
        (32., 16.),
        (36., 26.),
        (42., 26.),
    ];
    let points = line.into_iter().map(|(x, y)| top + vec2(x, y)).collect();
    p.add(Shape::line(points, Stroke::new(1.7_f32, pal.trace)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn listing(paths: Vec<PathBuf>) -> Listing {
        Listing {
            files: paths,
            ..Listing::default()
        }
    }

    #[test]
    fn only_a_successful_listing_can_report_an_empty_folder() {
        let mut list = Index::default();
        assert_eq!(list.scan, Scan::Unlisted);
        list.start(Path::new("save"));
        assert_eq!(list.scan, Scan::Updating);
        list.failed();
        assert_eq!(list.scan, Scan::Failed);
        list.replace(Listing::default());
        assert_eq!(list.scan, Scan::Listed);
        list.clear();
        assert_eq!(list.scan, Scan::Unlisted);
    }

    #[test]
    fn browsing_an_old_library_never_creates_or_retargets_the_save_folder() {
        let temp = tempdir().unwrap();
        let save = temp.path().join("RustCapX");
        let root = temp.path().join("CapFrameX");
        let game = root.join("Game");
        let run = game.join("older.cfx.json");
        fs::create_dir_all(&game).unwrap();
        fs::write(&run, b"not read by the browser").unwrap();
        let mut list = Index::default();
        assert_eq!(list.folder(&save), save);
        let missing = list.start(&save).run();
        list.accept(&save, missing).unwrap();
        assert_eq!(list.scan, Scan::Listed);
        list.browse(root.clone());
        let first = list.start(&save).run();
        list.accept(&save, first).unwrap();
        assert_eq!(list.listing.folders, std::slice::from_ref(&game));
        assert!(list.listing.files.is_empty());
        assert!(!list.enter(&save, root.join("other")));
        assert!(!list.can_go_up());
        list.up(&save);
        assert_eq!(list.folder(&save), root);
        assert!(list.enter(&save, game));
        assert!(list.can_go_up());
        let next = list.start(&save).run();
        list.accept(&save, next).unwrap();
        assert_eq!(list.listing.files, std::slice::from_ref(&run));
        list.mark(&run, true);
        list.filter = "older".into();
        list.watch = true;
        list.up(&save);
        assert_eq!(list.folder(&save), root);
        assert!(!list.can_go_up() && !list.watch);
        assert!(list.filter.is_empty() && list.marked.is_empty() && list.listing.files.is_empty());
        list.clear();
        assert_eq!(list.folder(&save), save);
        assert!(!save.exists());
        assert_eq!(fs::read(run).unwrap(), b"not read by the browser");
    }

    #[test]
    fn a_late_listing_or_failure_cannot_replace_a_newer_request_even_after_returning() {
        let temp = tempdir().unwrap();
        let save = temp.path();
        let mut list = Index::default();
        let old = list.start(save).run();
        list.browse(save.join("gone"));
        let failure = list.start(save).run();
        list.clear();
        fs::write(save.join("current.csv"), b"").unwrap();
        let current = list.start(save).run();
        list.accept(save, old).unwrap();
        list.accept(save, failure).unwrap();
        assert_eq!(list.scan, Scan::Updating);
        list.accept(save, current).unwrap();
        assert_eq!(list.listing.files, [save.join("current.csv")]);
        let earlier = list.start(save).run();
        list.start(save);
        list.accept(save, earlier).unwrap();
        assert_eq!(list.scan, Scan::Updating);
    }

    #[test]
    fn a_missing_browse_folder_clears_stale_files_and_stops_polling() {
        let temp = tempdir().unwrap();
        let root = temp.path().join("missing");
        let mut list = Index::default();
        list.browse(root.clone());
        let file = root.join("previous.csv");
        list.replace(listing(vec![file.clone()]));
        list.mark(&file, true);
        list.watch = true;
        let failed = list.start(temp.path()).run();
        assert!(list.accept(temp.path(), failed).is_err());
        assert_eq!(list.scan, Scan::Failed);
        assert!(!root.exists() && !list.watch);
        assert!(list.listing.files.is_empty() && list.marked.is_empty());
    }

    #[test]
    fn filtering_and_refresh_preserve_selection_by_path_and_click_order() {
        let mut list = Index::default();
        let files = ["Zulu.csv", "Åbo.csv", "alpha.JSON"].map(PathBuf::from);
        list.replace(listing(files.to_vec()));
        assert_eq!(list.matched, [0, 1, 2]);
        list.mark(&files[2], true);
        list.mark(&files[1], true);
        list.mark(&files[2], true);
        list.alphabetical = true;
        list.filter_names();
        assert_eq!(list.matched, [2, 0, 1]);
        list.filter = "  ÅB ".into();
        list.filter_names();
        assert_eq!(list.matched, [1]);
        assert_eq!(list.marked, [files[2].clone(), files[1].clone()]);
        list.replace(listing(vec![files[1].clone(), files[0].clone()]));
        assert_eq!(list.marked, files[1..2]);
        assert_eq!(list.matched, [0]);
        list.clear();
        assert!(list.marked.is_empty() && list.listing.files.is_empty());
    }

    #[test]
    fn marks_are_bounded_and_refresh_is_opt_in_idle_only() {
        let mut list = Index::default();
        for i in 0..MAX_BATCH + 3 {
            list.mark(Path::new(&format!("item{i}.csv")), true);
        }
        assert_eq!(list.marked.len(), MAX_BATCH);
        list.mark(Path::new("item0.csv"), false);
        assert_eq!(list.marked.len(), MAX_BATCH - 1);
        let now = Instant::now();
        assert_eq!(list.next_scan(true, now), None);
        list.watch = true;
        assert_eq!(list.next_scan(false, now), None);
        assert_eq!(list.next_scan(true, now), Some(Duration::ZERO));
        list.last_scan = Some(now);
        assert_eq!(list.next_scan(true, now), Some(INTERVAL));
        assert_eq!(list.next_scan(true, now + INTERVAL), Some(Duration::ZERO));
        list.failed();
        assert_eq!(list.next_scan(true, now + INTERVAL), None);
    }
}
