//! Metadata-only record browser. The background job lists names in modification
//! order. Filtering and sorting only run when names or controls change.
use super::{Desktop, Page, library::library_tip, list, records::format_path, ui::*};
use crate::storage::{self, Listing};
use anyhow::Result;
use gpui::{Context, Div, SharedString, Stateful, Task, div, prelude::*};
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
    /// `None` if the save folder is not there.
    listing: Result<Option<Listing>>,
}

impl Request {
    pub fn run(self) -> Response {
        let root = self.root.as_deref().unwrap_or(&self.folder);
        let listing = storage::browse(root, &self.folder)
            .map(Some)
            .or_else(|error| {
                // The save folder is created on the first save, so it is no error
                // that it is missing. For a folder chosen for browsing it is one.
                if self.root.is_none()
                    && error
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                {
                    Ok(None)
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
    Missing,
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
    wakeup: Option<Task<()>>,
    folders_collapsed: bool,
    /// The file the keyboard is at. A refresh can move it to another row.
    cursor: Option<PathBuf>,
    /// Another order or filter starts again at the top.
    order: usize,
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
        self.wakeup = None;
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
            Ok(Some(listing)) => {
                self.replace(listing);
                Ok(())
            }
            Ok(None) => {
                self.replace(Listing::default());
                self.scan = Scan::Missing;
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
        self.wakeup = None;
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

    fn set_filter(&mut self, value: String) {
        self.filter = value;
        self.reorder();
    }

    fn sort_by_name(&mut self, alphabetical: bool) {
        if self.alphabetical != alphabetical {
            self.alphabetical = alphabetical;
            self.reorder();
        }
    }

    fn reorder(&mut self) {
        self.filter_names();
        self.cursor = None;
        self.order += 1;
    }

    /// The file in a row of the list.
    fn file(&self, row: usize) -> Option<&PathBuf> {
        self.listing.files.get(*self.matched.get(row)?)
    }

    fn navigation(
        &self,
        lang: super::language::Language,
        idle: bool,
        cx: &mut Context<Desktop>,
    ) -> Div {
        let p = colors(cx);
        let mut nav = col().w_full().gap(px(6.));
        if self.location.is_some() {
            nav = nav.child(
                row()
                    .flex_wrap()
                    .when(self.can_go_up(), |bar| {
                        bar.child(button(
                            "library-up",
                            lang.text("Up one level"),
                            false,
                            idle,
                            cx,
                            |app| {
                                if app.library_idle() && app.library.can_go_up() {
                                    app.library.up(&app.prefs.recordings);
                                    app.refresh_library();
                                }
                            },
                        ))
                    })
                    .child(button(
                        "library-back",
                        lang.text("Back to save folder"),
                        false,
                        idle,
                        cx,
                        |app| {
                            if app.library_idle() {
                                app.library.clear();
                                app.refresh_library();
                            }
                        },
                    )),
            );
        }
        let count = self.listing.folders.len();
        if count == 0 {
            return nav;
        }
        if self.at_depth_limit() {
            return nav.child(label(
                lang.text("Choose Browse to start from a deeper folder."),
                13.,
                p.muted,
            ));
        }

        let omitted = self.listing.omitted_folders;
        let expanded = !self.folders_collapsed;
        nav = nav.child(row().child(fold(
            "library-folders",
            lang.message("Subfolders ({})", [(count + omitted).to_string()]),
            expanded,
            cx,
            |app| {
                app.library.folders_collapsed = !app.library.folders_collapsed;
            },
        )));
        if !expanded {
            return nav;
        }
        if omitted > 0 {
            nav = nav.child(label(
                lang.message(
                    "Showing the first {} folders by name. Use {} to choose another.",
                    [count.to_string(), lang.text("Browse…").into()],
                ),
                13.,
                p.muted,
            ));
        }
        let enter = |app: &mut Desktop, folder: PathBuf| {
            if app.library_idle() && app.library.enter(&app.prefs.recordings, folder) {
                app.refresh_library();
            }
        };
        nav.child(
            list::list(
                "library-subfolders",
                lang.text("Subfolders"),
                count,
                (list::CHOICE, 3),
                cx,
                move |app, i, _, cx| {
                    let path = app.library.listing.folders.get(i)?;
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let id = SharedString::from(format!("library-enter-{path:?}"));
                    let (folder, tip) = (path.clone(), path.display().to_string());
                    let act = move |app: &mut Desktop| enter(app, folder.clone());
                    Some(list::choice(id, &name, tip, false, idle, cx, act))
                },
            )
            .on_key("enter", move |app, i| {
                if let Some(folder) = app.library.listing.folders.get(i).cloned() {
                    enter(app, folder);
                }
            }),
        )
    }

    fn controls(
        &self,
        lang: super::language::Language,
        idle: bool,
        cx: &mut Context<Desktop>,
    ) -> Div {
        let p = colors(cx);
        row().w_full().flex_wrap()
            .child(input("library-filter", self.filter.clone(), lang.text("Filter by filename"), cx,
                |app, text| app.library.set_filter(text))
                .flex_1().min_w(px(190.)))
            .child(choice("library-newest", lang.text("Newest"), !self.alphabetical, true, cx,
                |app| app.library.sort_by_name(false)))
            .child(choice("library-alphabetical", "A–Z", self.alphabetical, true, cx,
                |app| app.library.sort_by_name(true)))
            .child(button("library-refresh", lang.text("Refresh"), false, idle, cx, |app| {
                if app.library_idle() {
                    app.refresh_library();
                }
            }))
            .child(toggle("library-watch", lang.text("Auto-refresh"), self.watch, true, cx, |app, enabled| {
                    app.library.watch = enabled;
                    if !enabled {
                        app.library.wakeup = None;
                    }
                })
                .tooltip(library_tip(
                    lang.text("List filenames every five seconds while this page is open and idle. No records open automatically."), p,
                )))
    }

    /// Only the row that the keyboard is at has tab stops, so Tab leaves a long list.
    fn file_row(
        &self,
        lang: super::language::Language,
        path: &Path,
        active: bool,
        cx: &mut Context<Desktop>,
    ) -> Stateful<Div> {
        let p = colors(cx);
        let checked = self.marked.iter().any(|marked| marked == path);
        let available = checked || self.marked.len() < MAX_BATCH;
        let selection = path.to_owned();
        let open = path.to_owned();
        let name = format_path(path);
        // A refresh can reorder rows between mouse down and mouse up. Keep
        // pending clicks and focus attached to the path, not its list index.
        row()
            .id(SharedString::from(format!("library-file-{path:?}")))
            .w_full()
            .h(px(40.))
            .rounded(px(8.))
            .aria_label(name.clone())
            .when(checked, |row| row.bg(p.tile))
            .child(
                toggle(
                    "library-mark",
                    "",
                    checked,
                    available,
                    cx,
                    move |app, enabled| {
                        app.library.mark(&selection, enabled);
                    },
                )
                .aria_label(lang.message("Select {} for opening", [name.to_string()]))
                .tab_stop(active)
                .tooltip(library_tip(lang.text("Select for opening"), p)),
            )
            .child(
                button(
                    "library-open",
                    lang.text("Open"),
                    false,
                    true,
                    cx,
                    move |app| app.enqueue_paths(vec![open.clone()]),
                )
                .aria_label(lang.message("Open {}", [name.to_string()]))
                .tab_stop(active),
            )
            .child(
                label(name, 14., p.text)
                    .id("library-filename")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .tooltip(library_tip(path.display().to_string(), p)),
            )
    }

    fn files(&self, lang: super::language::Language, cx: &mut Context<Desktop>) -> Div {
        let p = colors(cx);
        let mut files = col().w_full().gap(px(8.));
        let count = self.listing.files.len();
        if self.listing.omitted_files > 0 {
            files = files.child(label(
                lang.message(
                    "Showing the newest {} files. Open the other {} files with {}",
                    [
                        count.to_string(),
                        self.listing.omitted_files.to_string(),
                        lang.text("Open record…").into(),
                    ],
                ),
                13.,
                p.muted,
            ));
        }
        if count > 0 {
            let mut bar = row().flex_wrap().child(label(
                lang.message(
                    "{} of {} files",
                    [self.matched.len().to_string(), count.to_string()],
                ),
                13.,
                p.muted,
            ));
            if self.marked.is_empty() {
                bar = bar.child(label(
                    lang.message("Select up to {} to open together.", [MAX_BATCH.to_string()]),
                    13.,
                    p.muted,
                ));
            } else {
                bar = bar
                    .child(
                        button(
                            "library-open-selected",
                            lang.message("Open selected ({})", [self.marked.len().to_string()]),
                            true,
                            true,
                            cx,
                            |app| {
                                let files = std::mem::take(&mut app.library.marked);
                                app.enqueue_paths(files);
                            },
                        )
                        .tooltip(library_tip(
                            lang.text("Open in selection order, including checked files outside this filter."),
                            p,
                        )),
                    )
                    .child(button(
                        "library-clear-selection",
                        lang.text("Clear selection"),
                        false,
                        true,
                        cx,
                        |app| app.library.marked.clear(),
                    ));
            }
            files = files.child(bar);
        }
        if self.matched.is_empty() {
            return files.child(self.empty_list(lang, cx));
        }

        let cursor = self.cursor.as_ref().and_then(|path| {
            let mut rows = self.matched.iter();
            rows.position(|&i| self.listing.files[i] == *path)
        });
        // Only build controls and clone paths for the visible part of a large directory.
        files.child(
            list::list(
                ("library-files", self.order),
                lang.text("Recordings"),
                self.matched.len(),
                (40., 8),
                cx,
                move |app, row, active, cx| {
                    let path = app.library.file(row)?;
                    Some(app.library.file_row(lang, path, active, cx))
                },
            )
            .at(cursor.unwrap_or(0))
            .tall()
            .follow(|app, row| app.library.cursor = app.library.file(row).cloned())
            .on_key("enter", |app, row| {
                if let Some(path) = app.library.file(row).cloned() {
                    app.enqueue_paths(vec![path]);
                }
            })
            .on_key("space", |app, row| {
                if let Some(path) = app.library.file(row).cloned() {
                    let marked = app.library.marked.contains(&path);
                    app.library.mark(&path, !marked);
                }
            }),
        )
    }

    fn empty_list(&self, lang: super::language::Language, cx: &mut Context<Desktop>) -> Div {
        let p = colors(cx);
        let filtered = !self.listing.files.is_empty();
        let (title, message) = if filtered {
            (
                lang.text("No matches"),
                lang.text("Try a shorter filename or clear the filter."),
            )
        } else {
            match self.scan {
                Scan::Unlisted => (
                    lang.text("Recordings"),
                    lang.text("Choose Refresh to list captures from this folder."),
                ),
                Scan::Updating => (lang.text("Reading folder…"), lang.text("Looking for compatible recordings.")),
                Scan::Missing => (
                    lang.text("Folder not found"),
                    lang.text("Your first recording creates it. If it was there before, connect its drive or choose where it is now."),
                ),
                Scan::Failed => (
                    lang.text("Folder unavailable"),
                    lang.text("Check the folder path or choose another folder, then refresh."),
                ),
                Scan::Listed => (
                    lang.text("No recordings in this folder"),
                    lang.text("Choose a folder with CSV or JSON recordings."),
                ),
            }
        };
        col()
            .w_full()
            .items_center()
            .p(px(18.))
            .gap(px(7.))
            .bg(p.bg)
            .rounded(px(12.))
            .child(folder_mark(p))
            .child(heading(title, p))
            .child(label(message, 13., p.muted))
            .when(filtered, |panel| {
                panel.child(button(
                    "library-clear-filter",
                    lang.text("Clear filter"),
                    false,
                    true,
                    cx,
                    |app| app.library.set_filter(String::new()),
                ))
            })
    }
}

impl Desktop {
    pub(super) fn library_idle(&self) -> bool {
        !self.jobs.busy() && !self.live.busy()
    }

    pub(super) fn recording_index(&mut self, cx: &mut Context<Self>) -> Div {
        // Only request a render from the timer. Recheck page visibility and busy state
        // in this method before touching the filesystem, even after a delayed wakeup.
        if self.page == Page::Library
            && let Some(delay) = self.library.next_scan(self.library_idle(), Instant::now())
        {
            if delay.is_zero() {
                self.refresh_library();
            } else if self.library.wakeup.is_none() {
                self.library.wakeup = Some(cx.spawn(async move |desktop, cx| {
                    let mut delay = delay;
                    loop {
                        cx.background_executor().timer(delay).await;
                        let updated = cx.try_update(|cx| {
                            let _ = desktop.update(cx, |app, cx| {
                                app.library.wakeup = None;
                                if app.page == Page::Library {
                                    cx.notify();
                                }
                            });
                        });
                        if !matches!(updated, Err(gpui::AppAccessError::Borrowed { .. })) {
                            break;
                        }
                        delay = std::time::Duration::from_millis(100);
                    }
                }));
            }
        }
        let idle = self.library_idle();
        let mut browser = col().w_full();
        if self.library.location.is_some() || !self.library.listing.folders.is_empty() {
            browser = browser.child(self.library.navigation(self.prefs.language, idle, cx));
        }
        browser
            .child(self.library.controls(self.prefs.language, idle, cx))
            .child(self.library.files(self.prefs.language, cx))
    }
}

fn folder_mark(p: Palette) -> Div {
    col()
        .gap(px(0.))
        .child(div().w(px(19.)).h(px(6.)).rounded_t(px(3.)).bg(p.muted))
        .child(
            row()
                .w(px(46.))
                .h(px(30.))
                .gap(px(3.))
                .justify_center()
                .rounded(px(5.))
                .border_1()
                .border_color(p.muted)
                .bg(p.panel)
                .children(
                    [5., 11., 7., 16., 9.]
                        .map(|height| div().w(px(3.)).h(px(height)).rounded_full().bg(p.accent)),
                ),
        )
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
        assert_eq!(list.scan, Scan::Missing);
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
        list.sort_by_name(true);
        assert_eq!(list.matched, [2, 0, 1]);
        list.set_filter("  ÅB ".into());
        assert_eq!(list.matched, [1]);
        assert_eq!(list.marked, [files[2].clone(), files[1].clone()]);
        list.replace(listing(vec![files[1].clone(), files[0].clone()]));
        assert_eq!(list.marked, files[1..2]);
        assert_eq!(list.matched, [0]);
        list.set_filter("no such file".into());
        assert!(list.matched.is_empty());
        assert_eq!(list.marked, files[1..2]);
        list.set_filter(String::new());
        list.sort_by_name(false);
        assert_eq!(list.matched, [0, 1]);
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

    /// A message loop inside an update, as a file dialog once ran it, delivers the timer while the
    /// app is borrowed.
    #[test]
    fn auto_refresh_outlives_a_message_loop_inside_an_update() {
        let folder = tempdir().unwrap();
        let mut test = gpui::TestAppContext::builder()
            .with_seed(0)
            .with_text_system(gpui_platform_windows::text_system().unwrap())
            .build();
        let (app, _view) = test.add_window_view(|_, _| {
            let mut app = Desktop::default();
            app.prefs.recordings = folder.path().to_owned();
            app.library.watch = true;
            app.library.replace(Listing::default());
            app.select_page(Page::Library);
            app
        });
        test.run_until_parked_with_frame();
        let waits = |test: &gpui::TestAppContext| {
            app.read_with(test, |app, _| app.library.wakeup.is_some())
        };
        assert!(waits(&test), "drawing the page starts the timer");
        let driver = test.driver().clone();
        app.update(&mut test, |_, _| driver.advance_clock(INTERVAL));
        assert!(waits(&test), "nobody could be told");
        test.advance_clock(Duration::from_millis(100));
        assert!(!waits(&test), "the page is drawn again and refreshes");
        test.quit();
        test.run_until_parked();
    }
}
