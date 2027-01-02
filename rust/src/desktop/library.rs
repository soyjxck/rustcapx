use super::{Desktop, Page, records::*, ui::*};
use gpui::{App, Context, Div, FontWeight, Window, div, prelude::*};
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod comment;

/// A capture or asynchronous open can complete while the modal is up.
/// Consent to include labels belongs exclusively to this snapshot.
pub(super) struct ExportDialog {
    source: Arc<crate::model::Session>,
    selection: Selection,
    timing: crate::model::Timing,
    page: Page,
    example: bool,
    folder: PathBuf,
    labels: bool,
}

pub(super) struct EditDetails {
    id: Id,
    title: String,
    comment: String,
    cpu: String,
    gpu: String,
}

impl EditDetails {
    fn new(record: &Record) -> Self {
        Self {
            id: record.id,
            title: record.data.title.clone(),
            comment: record.data.comment.clone(),
            cpu: record.data.cpu.clone(),
            gpu: record.data.gpu.clone(),
        }
    }

    fn unchanged(&self, record: &Record) -> bool {
        self.title == record.data.title
            && self.comment == record.data.comment
            && self.cpu == record.data.cpu
            && self.gpu == record.data.gpu
    }
}

fn short_label(mut value: String) -> String {
    if let Some((end, _)) = value.char_indices().nth(256) {
        value.truncate(end);
    }
    value
}

pub(super) fn library_tip(
    text: impl Into<String>,
    _: Palette,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    tip(text.into())
}

fn folder_row(title: &'static str, folder: &Path, action: impl IntoElement, p: Palette) -> Div {
    let path = folder.display().to_string();
    row()
        .w_full()
        .child(
            col()
                .flex_1()
                .min_w(px(0.))
                .gap(px(3.))
                .child(label(title, 14., p.text).font_weight(FontWeight::SEMIBOLD))
                .child(
                    label(path.clone(), 13., p.muted)
                        .id(title)
                        .truncate()
                        .tooltip(library_tip(path, p)),
                ),
        )
        .child(action)
}

fn record_target(r: &Record, current: Selection) -> Selection {
    if current.record == r.id {
        current
    } else {
        Selection {
            record: r.id,
            run: primary(&r.data),
        }
    }
}

/// Keep the unsaved state visible even when an imported title is truncated.
fn record_summary(
    lang: super::language::Language,
    r: &Record,
    name: &str,
    target: Selection,
    cx: &mut Context<Desktop>,
) -> Div {
    let p = colors(cx);
    let count = r.data.runs.len();
    let total = r
        .data
        .runs
        .iter()
        .map(|run| run.frames.len())
        .sum::<usize>();
    let info = if r.prior_version {
        lang.text("Earlier snapshot").to_owned()
    } else if r.example {
        lang.text("Includes synthetic data").to_owned()
    } else if let Some(p) = &r.path {
        format_path(p)
    } else {
        lang.text("In memory").to_owned()
    };
    let caption = if count == 1 {
        lang.message("1 run  ·  {} frames  ·  {}", [total.to_string(), info])
    } else {
        lang.message(
            "{} runs  ·  {} frames  ·  {}",
            [count.to_string(), total.to_string(), info],
        )
    };
    let detail = r
        .path
        .as_ref()
        .map_or_else(|| caption.clone(), |path| path.display().to_string());
    col()
        .flex_1()
        .min_w(px(190.))
        .gap(px(3.))
        .child(
            row()
                .w_full()
                .when(r.unsaved, |line| {
                    line.child(
                        label(lang.text("Unsaved"), 13., p.gold)
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_none(),
                    )
                })
                .child(
                    label(name, 15., p.text)
                        .id(("library-title", r.id))
                        .font_weight(FontWeight::SEMIBOLD)
                        .min_w(px(0.))
                        .truncate()
                        .text_ellipsis_middle()
                        .cursor_pointer()
                        .tooltip(library_tip(name.to_owned(), p))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.view_record(target);
                            cx.notify();
                        })),
                ),
        )
        .child(
            label(caption, 13., p.muted)
                .id(("library-summary", r.id))
                .truncate()
                .text_ellipsis_middle()
                .tooltip(library_tip(detail, p)),
        )
}

impl Desktop {
    /// What an open record is called where it has to be told from all others.
    pub(super) fn record_name(&self, id: Id) -> Option<String> {
        let place = self.records.iter().position(|r| r.id == id)?;
        let mut names = record_names(&self.records, self.prefs.language);
        Some(names.swap_remove(place))
    }

    pub(super) fn library_page(&mut self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let toolbar = row()
            .w_full()
            .flex_wrap()
            .child(heading(lang.text("Open records"), p))
            .child(label(self.records.len().to_string(), 14., p.muted))
            .child(div().flex_1())
            .when(self.pins.len() >= 2, |bar| {
                bar.child(button(
                    "library-compare",
                    lang.message("Compare pinned ({})", [self.pins.len().to_string()]),
                    false,
                    true,
                    cx,
                    |app| {
                        app.pacer.comparing = false;
                        app.navigate(Page::Compare);
                    },
                ))
            })
            .child(
                button_with_context(
                    "library-open-file",
                    lang.text("Open record…"),
                    true,
                    true,
                    cx,
                    Self::open_dialog,
                )
                .debug_selector(|| "library-open-file".to_owned()),
            );
        let records = card(p)
            .child(toolbar)
            .child(label(
                lang.text(
                    "Drop CSV or JSON files into any view. Editing always creates a separate copy.",
                ),
                13.,
                p.muted,
            ))
            .children(
                self.records
                    .iter()
                    .zip(record_names(&self.records, self.prefs.language))
                    .rev()
                    .map(|(r, name)| self.record_row(r, &name, cx)),
            );

        let browser = self.recording_index(cx);
        let idle = self.library_idle();
        let save = &self.prefs.recordings;
        let folder = self.library.folder(save);
        let browse = button_with_context(
            "library-browse",
            lang.text("Browse…"),
            false,
            idle,
            cx,
            Self::browse_recordings,
        );
        let folders = card(p)
            .child(folder_row(lang.text("Save recordings to"), save,
                button_with_context("library-change", lang.text("Change…"), false, idle, cx, |app, cx| {
                    if app.library_idle() {
                        app.choose_folder(cx);
                    }
                }), p))
            .child(if folder == save {
                row().w_full()
                    .child(browse)
                    .child(label(
                        lang.text("Browse older CapFrameX JSON or CSV recordings without changing the save folder."),
                        13., p.muted,
                    ).flex_1())
            } else {
                folder_row(lang.text("Browsing this session"), folder, browse, p)
            })
            .child(browser);
        col().w_full().child(records).child(folders)
    }

    fn record_row(&self, r: &Record, name: &str, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let id = r.id;
        let target = record_target(r, self.current);
        let pinned = self.pins.contains(&target);
        let verb = if pinned {
            lang.text("Pinned")
        } else {
            lang.text("Pin")
        };
        let title = if r.data.runs.len() == 1 {
            verb.to_owned()
        } else {
            lang.message("{} run {}", [verb.to_owned(), (target.run + 1).to_string()])
        };
        let mut actions = row()
            .flex_wrap()
            .child(button(
                ("library-view", id),
                lang.text("View"),
                false,
                true,
                cx,
                move |app| app.view_record(target),
            ))
            .child(
                button(("library-pin", id), title, pinned, true, cx, move |app| {
                    app.pin(target)
                })
                .tooltip(library_tip(
                    lang.text("Toggle this run in Compare. The first pin is the baseline."),
                    p,
                )),
            )
            .child(button(
                ("library-edit", id),
                lang.text("Edit"),
                false,
                true,
                cx,
                move |app| {
                    app.edit_dialog = app.find(id).map(EditDetails::new);
                },
            ));
        if r.unsaved {
            actions = actions.child(button(
                ("library-save", id),
                lang.text("Save"),
                false,
                !self.jobs.writing(),
                cx,
                move |app| app.save(id),
            ));
            actions = actions.child(
                button(
                    ("library-discard", id),
                    lang.text("Discard…"),
                    false,
                    !self.jobs.writing(),
                    cx,
                    move |app| {
                        app.discard_record = Some(id);
                    },
                )
                .tooltip(library_tip(
                    lang.text("Discard this unsaved workspace copy only"),
                    p,
                )),
            );
        } else if id != 1 {
            actions = actions.child(
                button(
                    ("library-close", id),
                    lang.text("Close"),
                    false,
                    true,
                    cx,
                    move |app| {
                        if app.find(id).is_some_and(|r| !r.unsaved) {
                            app.remove_from_workspace(id);
                        }
                    },
                )
                .tooltip(library_tip(lang.text("Remove from the workspace only"), p)),
            );
        }
        row()
            .w_full()
            .flex_wrap()
            .px(px(12.))
            .py(px(9.))
            .rounded(px(12.))
            .border_l_2()
            .border_color(p.border)
            .when(id == self.current.record, |line| {
                line.bg(p.tile).border_color(p.accent)
            })
            .child(record_summary(lang, r, name, target, cx))
            .child(actions)
    }

    fn view_record(&mut self, target: Selection) {
        self.select(target);
        self.navigate(Page::Analysis);
    }

    fn browse_recordings(&mut self, cx: &mut Context<Self>) {
        if !self.library_idle() {
            return;
        }
        self.pick(crate::platform::Pick::Folder, cx, |app, folder| {
            if folder == app.prefs.recordings {
                app.library.clear();
            } else {
                app.library.browse(folder);
            }
            app.refresh_library();
        });
    }

    fn remove_from_workspace(&mut self, id: Id) {
        if id == 1 || self.find(id).is_none() {
            return;
        }
        self.records.retain(|r| r.id != id);
        self.pins.retain(|s| s.record != id);
        self.series.forget(id);
        if self.current.record == id {
            let r = self.records.last().expect("the example remains available");
            self.select(Selection {
                record: r.id,
                run: primary(&r.data),
            });
        }
        self.comparison = None;
    }

    pub(super) fn library_dialogs(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let lang = self.prefs.language;
        let (title, width, content) = if let Some(export) = &self.export_dialog {
            (
                lang.text("Export record"),
                600.,
                self.export_prompt(export, cx),
            )
        } else if let Some(details) = &self.edit_dialog {
            (
                lang.text("Edit a copy"),
                520.,
                self.edit_prompt(details, cx),
            )
        } else {
            let id = self.discard_record?;
            let Some(record) = self.discardable(id) else {
                // A pending save may have completed since the user opened the prompt.
                self.discard_record = None;
                return None;
            };
            (
                lang.text("Discard this unsaved record?"),
                450.,
                self.discard_prompt(record, cx),
            )
        };
        let p = colors(cx);
        let modal = div()
            .id("library-modal")
            .role(gpui::Role::Dialog)
            .aria_label(title)
            .w_full()
            .max_w(px(width))
            .max_h(gpui::relative(1.))
            .overflow_y_scroll()
            .bg(p.panel)
            .border_1()
            .border_color(p.border)
            .rounded(px(16.))
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                app.dismiss_library_dialog();
                cx.stop_propagation();
                cx.notify();
            }))
            .child(card(p).bg(p.panel).child(heading(title, p)).child(content));
        Some(
            div()
                .absolute()
                .inset_0()
                .p(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000088))
                .occlude()
                .child(crate::desktop::ui::Modal(modal)),
        )
    }

    /// Escape and backdrop clicks never abandon a changed draft. The explicit
    /// Cancel button remains available, including if the source is no longer open.
    pub(super) fn dismiss_library_dialog(&mut self) {
        if self.export_dialog.take().is_some() {
            return;
        }
        if let Some(draft) = &self.edit_dialog {
            if self.find(draft.id).is_some_and(|r| draft.unchanged(r)) {
                self.edit_dialog = None;
            }
        } else {
            self.discard_record = None;
        }
    }

    fn discardable(&self, id: Id) -> Option<&Record> {
        self.find(id).filter(|r| r.unsaved && r.id != 1)
    }

    fn confirm_discard(&mut self, id: Id) {
        if self.discard_record == Some(id) && !self.jobs.writing() {
            if self.discardable(id).is_some() {
                self.remove_from_workspace(id);
            }
            self.discard_record = None;
        }
    }

    fn discard_prompt(&self, r: &Record, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let id = r.id;
        let name = self.record_name(id).unwrap_or_default();
        col().w_full()
            .child(label(name, 15., p.gold).truncate().text_ellipsis_middle())
            .child(label(lang.text("Only this workspace copy will be lost. Files on disk and other records will stay unchanged."),
                13., p.muted))
            .child(row().flex_wrap()
                .child(button("library-keep", lang.text("Keep record"), true, true, cx, |app| app.discard_record = None))
                .child(button("library-confirm-discard", lang.text("Discard record"), false, !self.jobs.writing(), cx,
                    move |app| app.confirm_discard(id)).text_color(p.red)))
    }

    fn edit_prompt(&self, details: &EditDetails, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let id = details.id;
        let mut hardware =
            row()
                .w_full()
                .flex_wrap()
                .child(label(lang.text("Hardware labels"), 13., p.muted));
        if let Some(snapshot) = &self.machine {
            if !snapshot.cpu.is_empty() {
                let cpu = snapshot.cpu.clone();
                hardware = hardware.child(button(
                    "library-use-cpu",
                    lang.text("Use this CPU"),
                    false,
                    true,
                    cx,
                    move |app| {
                        if let Some(draft) = &mut app.edit_dialog {
                            draft.cpu = short_label(cpu.clone());
                        }
                    },
                ));
            }
            for (i, name) in snapshot.gpus.iter().enumerate() {
                let gpu = name.clone();
                hardware = hardware.child(
                    button(
                        ("library-use-gpu", i),
                        lang.message("Use {}", [name.to_string()]),
                        false,
                        true,
                        cx,
                        move |app| {
                            if let Some(draft) = &mut app.edit_dialog {
                                draft.gpu = short_label(gpu.clone());
                            }
                        },
                    )
                    .max_w(gpui::relative(1.))
                    .truncate(),
                );
            }
        }
        col()
            .w_full()
            .gap(px(9.))
            .child(label(lang.text("Title"), 13., p.muted))
            .child(
                input(
                    ("library-title-edit", id),
                    details.title.clone(),
                    lang.text("Title"),
                    cx,
                    |app, value| {
                        if let Some(draft) = &mut app.edit_dialog {
                            draft.title = short_label(value);
                        }
                    },
                )
                .flex_none()
                .w_full(),
            )
            .child(hardware)
            .child(
                input(
                    ("library-cpu", id),
                    details.cpu.clone(),
                    "CPU",
                    cx,
                    |app, value| {
                        if let Some(draft) = &mut app.edit_dialog {
                            draft.cpu = short_label(value);
                        }
                    },
                )
                .flex_none()
                .w_full(),
            )
            .child(
                input(
                    ("library-gpu", id),
                    details.gpu.clone(),
                    "GPU",
                    cx,
                    |app, value| {
                        if let Some(draft) = &mut app.edit_dialog {
                            draft.gpu = short_label(value);
                        }
                    },
                )
                .flex_none()
                .w_full(),
            )
            .child(label(lang.text("Comment"), 13., p.muted))
            .child(comment::field(details, lang.text("Comment"), cx))
            .child(label(
                lang.text(
                    "Comments stay in the local record and are omitted from summary exports.",
                ),
                13.,
                p.muted,
            ))
            .child(
                row()
                    .flex_wrap()
                    .child(
                        button(
                            "library-copy",
                            lang.text("Create copy"),
                            true,
                            !details.title.trim().is_empty() && self.find(id).is_some(),
                            cx,
                            Self::create_copy,
                        )
                        .debug_selector(|| "library-copy".into()),
                    )
                    .child(button(
                        "library-edit-cancel",
                        lang.text("Cancel"),
                        false,
                        true,
                        cx,
                        |app| app.edit_dialog = None,
                    )),
            )
    }

    fn create_copy(&mut self) {
        let Some(draft) = &self.edit_dialog else {
            return;
        };
        if draft.title.trim().is_empty() {
            return;
        }
        let Some(record) = self.find(draft.id) else {
            return;
        };
        let mut data = (*record.data).clone();
        let synthetic = record.example;
        let details = self.edit_dialog.take().expect("draft being copied");
        data.title = details.title.trim().to_owned();
        crate::edit::set_comment(&mut data, details.comment);
        data.cpu = details.cpu.trim().to_owned();
        data.gpu = details.gpu.trim().to_owned();
        self.insert(data, None, true, synthetic);
        self.inform(
            self.prefs
                .language
                .text("Edited copy ready. Save a copy to keep it."),
        );
    }

    pub(super) fn start_export(&mut self) {
        let r = self.selected();
        self.export_dialog = Some(ExportDialog {
            source: Arc::clone(&r.data),
            selection: self.current,
            timing: self.selected_timing(),
            page: self.page,
            example: r.example,
            folder: self.prefs.recordings.join("Exports"),
            labels: false,
        });
    }

    fn choose_export_folder(&mut self, cx: &mut Context<Self>) {
        self.pick(crate::platform::Pick::Folder, cx, |app, path| {
            if let Some(export) = &mut app.export_dialog {
                export.folder = path;
            }
        });
    }

    fn export_screenshot(&mut self) {
        if self.screenshot.is_none()
            && self
                .export_dialog
                .as_ref()
                .is_some_and(|dialog| dialog.matches(self))
            && let Some(dialog) = self.export_dialog.take()
        {
            self.request_screenshot(dialog.folder);
        }
    }

    fn export_prompt(&self, dialog: &ExportDialog, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let unchanged = dialog.matches(self);
        // The record can be closed while the dialog still holds its data.
        let name = self
            .record_name(dialog.selection.record)
            .unwrap_or_else(|| display_name(&dialog.source).to_owned());
        let scope = lang.text("Summaries include all runs in this record. Save a selection or combine pinned runs first to export a subset.");
        let consent = toggle(
            "library-export-labels",
            lang.text("Include names, hardware and date in summary reports"),
            dialog.labels,
            true,
            cx,
            |app, labels| {
                if let Some(export) = &mut app.export_dialog {
                    export.labels = labels;
                }
            },
        )
        .whitespace_normal()
        .h_auto()
        .min_h(px(34.));
        let mut content = col()
            .w_full()
            .gap(px(9.))
            .child(label(name, 15., p.blue).truncate().text_ellipsis_middle())
            .child(
                row()
                    .flex_wrap()
                    .child(label(timing_label(dialog.timing), 13., p.text))
                    .child(label(
                        lang.message(
                            "Run {} of {}",
                            [
                                (dialog.selection.run + 1).to_string(),
                                dialog.source.runs.len().to_string(),
                            ],
                        ),
                        13.,
                        p.muted,
                    ))
                    .when(dialog.example, |line| {
                        line.child(label(lang.text("Includes synthetic data"), 13., p.gold))
                    }),
            )
            .child(label(scope, 13., p.muted))
            .child(consent);
        for (output, description) in [
            (
                Output::Html,
                lang.text("Standalone charts and measurements for sharing"),
            ),
            (Output::Summary, lang.text("One spreadsheet row per run")),
            (
                Output::Json,
                lang.text("Structured metrics for other tools"),
            ),
            (
                Output::Frames,
                lang.text("Selected run only. Review raw identifiers before sharing."),
            ),
            (
                Output::Sensors,
                lang.text("Selected run only. Includes all local sensor labels."),
            ),
            (
                Output::Archive,
                lang.text("Full RustCapX record with comments, hardware and identifiers."),
            ),
        ] {
            let sensitive = matches!(output, Output::Frames | Output::Sensors | Output::Archive);
            content = content.child(
                row()
                    .w_full()
                    .child(
                        button(
                            output.label(),
                            output.label(),
                            false,
                            true,
                            cx,
                            move |app| {
                                if let Some(export) = app.export_dialog.take() {
                                    app.jobs.push(export.into_job(output));
                                }
                            },
                        )
                        .w(px(174.)),
                    )
                    .child(
                        label(description, 13., if sensitive { p.gold } else { p.muted }).flex_1(),
                    ),
            );
        }
        content
            .child(
                row()
                    .w_full()
                    .child(
                        button(
                            "library-window-png",
                            lang.text("Window PNG"),
                            false,
                            unchanged && self.screenshot.is_none(),
                            cx,
                            Self::export_screenshot,
                        )
                        .w(px(174.)),
                    )
                    .child(
                        label(
                            lang.text("Includes all visible labels and paths in this window."),
                            13.,
                            p.gold,
                        )
                        .flex_1(),
                    ),
            )
            .when(!unchanged, |panel| {
                panel.child(label(
                    lang.text(
                        "The workspace changed. This export still uses the original selection.",
                    ),
                    13.,
                    p.gold,
                ))
            })
            .child(folder_row(
                lang.text("Output folder"),
                &dialog.folder,
                button_with_context(
                    "library-export-folder",
                    lang.text("Choose…"),
                    false,
                    !self.live.busy(),
                    cx,
                    Self::choose_export_folder,
                ),
                p,
            ))
            .child(row().child(button(
                "library-export-cancel",
                lang.text("Cancel"),
                false,
                true,
                cx,
                |app| app.export_dialog = None,
            )))
    }
}

impl ExportDialog {
    fn matches(&self, app: &Desktop) -> bool {
        self.selection == app.current && self.page == app.page
    }

    fn into_job(self, output: Output) -> Job {
        Job::Export(
            output,
            self.folder,
            self.source,
            self.selection.run,
            self.timing,
            self.labels,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{Frame, Run, Session, Timing},
        storage,
    };

    fn data(title: &str) -> Session {
        Session {
            title: title.into(),
            runs: vec![Run {
                runtime: "Synthetic".into(),
                frames: vec![Frame {
                    present_ms: Some(8.),
                    ..Frame::default()
                }],
                ..Run::default()
            }],
            ..Session::default()
        }
    }

    #[cfg(all(windows, debug_assertions))]
    #[test]
    fn native_comment_editor_accepts_line_breaks_and_creates_a_separate_copy() {
        use gpui::{Entity, Modifiers, TestAppContext, point, size};

        struct Library(Entity<Desktop>);
        impl Render for Library {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.update(cx, |app, cx| {
                    begin_frame(Palette::new(app.prefs.appearance), cx);
                    div()
                        .relative()
                        .size_full()
                        .child(app.library_page(cx))
                        .children(app.library_dialogs(cx))
                })
            }
        }

        let mut test = TestAppContext::builder()
            .with_seed(0)
            .with_text_system(gpui_platform_windows::text_system().unwrap())
            .build();
        let app = test.new(|_| {
            let mut app = Desktop::default();
            app.insert(data("original"), None, false, true);
            app.select_page(Page::Library);
            app.edit_dialog = Some(EditDetails::new(app.selected()));
            app
        });
        let view = app.clone();
        let (_, mut window) = test.add_window_view(move |_, cx| {
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
            Library(view)
        });
        window.simulate_resize(size(px(940.), px(720.)));
        test.run_until_parked_with_frame();
        let field = window.debug_bounds("library-comment").unwrap().center();
        window.simulate_mouse_move(field, None, Modifiers::none());
        window.simulate_click(field, Modifiers::none());
        test.run_until_parked_with_frame();
        window.simulate_input("first");
        window.simulate_keystrokes("enter");
        window.simulate_input("second");
        test.run_until_parked_with_frame();
        window.simulate_click(point(px(5.), px(5.)), Modifiers::none());
        test.run_until_parked_with_frame();
        let copy = window.debug_bounds("library-copy").unwrap().center();
        window.simulate_mouse_move(copy, None, Modifiers::none());
        window.simulate_click(copy, Modifiers::none());
        test.run_until_parked_with_frame();
        app.read_with(&test, |app, _| {
            assert!(app.edit_dialog.is_none() && !app.jobs.busy());
            assert!(app.records[1].data.comment.is_empty());
            assert!(app.selected().unsaved);
            assert_eq!(app.selected().data.comment, "first\nsecond");
        });
        test.quit();
        test.run_until_parked();
    }

    #[test]
    fn browsing_a_different_folder_leaves_preferences_and_export_destination_alone() {
        let mut app = Desktop::default();
        let save = app.prefs.recordings.clone();
        let old = save.with_file_name("CapFrameX");
        app.library.browse(old.clone());
        app.start_export();
        assert_eq!(app.library.folder(&save), old);
        assert_eq!(app.prefs.recordings, save);
        assert_eq!(
            app.export_dialog.as_ref().unwrap().folder,
            save.join("Exports")
        );
    }

    #[test]
    fn changing_current_selection_never_retargets_an_export_or_reuses_consent() {
        let mut app = Desktop::default();
        let before = app.current;
        let root = app.prefs.recordings.clone();
        let source = Arc::clone(&app.selected().data);
        app.prefs.timing = Timing::Application;
        app.start_export();
        let dialog = app.export_dialog.as_mut().unwrap();
        dialog.labels = true;
        dialog.folder = PathBuf::from("only-for-this-export");
        app.dispatch(Ok(Completed::Opened(
            "another.json".into(),
            Arc::new(data("B")),
            OpenMode::Analyze,
        )));
        app.prefs.timing = Timing::Display;
        let frozen = app.export_dialog.as_ref().unwrap();
        assert_ne!(before, app.current);
        assert_eq!(frozen.selection, before);
        assert!(frozen.labels && Arc::ptr_eq(&source, &frozen.source));
        assert_eq!(frozen.timing, Timing::Application);
        assert_eq!(app.prefs.recordings, root);
        app.export_screenshot();
        assert!(app.screenshot.is_none());
        let job = app.export_dialog.take().unwrap().into_job(Output::Summary);
        let Job::Export(Output::Summary, folder, session, run, timing, labels) = job else {
            panic!("expected a summary export");
        };
        assert!(labels && Arc::ptr_eq(&session, &source));
        assert_eq!(folder, PathBuf::from("only-for-this-export"));
        assert_eq!(run, before.run);
        assert_eq!(timing, Timing::Application);
        app.start_export();
        let next = app.export_dialog.as_ref().unwrap();
        assert!(!next.labels);
        assert_eq!(next.folder, root.join("Exports"));
        assert_eq!(next.source.title, "B");
    }

    #[test]
    fn library_actions_use_the_current_run_or_the_other_records_primary_run() {
        let mut app = Desktop::default();
        let mut source = data("two runs");
        let mut second = source.runs[0].clone();
        second.frames.push(Frame::default());
        source.runs.push(second);
        let id = app.insert(source, None, false, true);
        let first = Selection { record: id, run: 0 };
        app.select(first);
        assert_eq!(record_target(app.selected(), app.current), first);
        app.select(Selection { record: 1, run: 0 });
        let target = record_target(app.find(id).unwrap(), app.current);
        assert_eq!(target, Selection { record: id, run: 1 });
        app.view_record(target);
        assert_eq!(app.page, Page::Analysis);
        assert_eq!(app.current, target);
    }

    #[test]
    fn only_an_explicit_cancel_can_dismiss_dirty_edits_and_copy_uses_the_original() {
        let mut app = Desktop::default();
        let id = app.insert(data("before"), Some("record.json".into()), false, true);
        app.edit_dialog = Some(EditDetails::new(app.selected()));
        app.dismiss_library_dialog();
        assert!(app.edit_dialog.is_none());
        app.edit_dialog = Some(EditDetails::new(app.selected()));
        app.edit_dialog.as_mut().unwrap().title = "   ".into();
        app.create_copy();
        assert_eq!(app.records.len(), 2);
        app.dismiss_library_dialog();
        let draft = app.edit_dialog.as_mut().unwrap();
        draft.title = "  after  ".into();
        draft.cpu = "   CPU  ".into();
        draft.gpu = short_label("🚀".repeat(257));
        draft.comment = "one\ntwo".into();
        let mut incoming = data("new arrival");
        incoming.runs[0].frames.push(Frame::default());
        app.insert(incoming, None, false, false);
        app.create_copy();
        let copy = app.selected();
        assert!(copy.unsaved && copy.example && copy.path.is_none());
        assert_eq!(copy.data.runs[0].frames.len(), 1);
        assert_eq!(copy.data.title, "after");
        assert_eq!(copy.data.cpu, "CPU");
        assert_eq!(copy.data.gpu, "🚀".repeat(256));
        assert_eq!(copy.data.comment, "one\ntwo");
        assert_eq!(app.find(id).unwrap().data.title, "before");
        assert!(app.find(id).unwrap().data.comment.is_empty());
        assert!(app.edit_dialog.is_none() && !app.jobs.busy());
    }

    #[test]
    fn a_save_in_progress_or_just_finished_blocks_an_old_discard_confirmation() {
        let mut app = Desktop::default();
        let id = app.insert(data("saving"), None, true, true);
        app.discard_record = Some(id);
        let tx = app.jobs.hold_save(id);
        app.confirm_discard(id);
        assert!(app.selected().unsaved);
        assert_eq!(app.discard_record, Some(id));
        tx.send(Ok(Completed::Saved(id, "saved.json".into())))
            .unwrap();
        let saved = app.jobs.poll_write().unwrap();
        app.dispatch(saved);
        app.confirm_discard(id);
        assert!(!app.find(id).unwrap().unsaved);
        assert!(app.discard_record.is_none());
    }

    #[test]
    fn explicit_reopen_refreshes_disk_values_and_preserves_prior_pins() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("source.json");
        let mut app = Desktop::default();
        storage::save_archive(&path, &data("before")).unwrap();
        app.dispatch(Job::Open(path.clone(), None, OpenMode::Analyze).execute());
        let initial = app.current;
        assert!(app.selected().example);
        app.pin(initial);
        let previous = Arc::clone(&app.selected().data);
        app.dispatch(Job::Open(path.clone(), Some(previous.clone()), OpenMode::Analyze).execute());
        assert_eq!(app.current, initial);
        assert_eq!(app.records.len(), 2);
        std::fs::write(&path, serde_json::to_vec(&data("after")).unwrap()).unwrap();
        app.dispatch(Job::Open(path, Some(previous), OpenMode::Analyze).execute());
        assert_ne!(app.current, initial);
        assert_eq!(app.selected().data.title, "after");
        assert!(!app.selected().prior_version);
        assert!(app.find(initial.record).unwrap().prior_version);
        assert_eq!(app.pins, [initial]);
    }

    #[test]
    fn discarding_one_unsaved_copy_leaves_other_records_and_files_intact() {
        let mut app = Desktop::default();
        let keep = app.insert(data("retain"), None, true, true);
        let draft = app.insert(data("discard"), None, true, true);
        app.pin(app.current);
        app.discard_record = Some(draft);
        app.dismiss_library_dialog();
        app.confirm_discard(draft);
        assert_eq!(app.current.record, draft);
        app.discard_record = Some(draft);
        app.confirm_discard(draft);
        assert_eq!(app.current.record, keep);
        assert!(app.selected().unsaved && app.pins.is_empty() && !app.jobs.busy());
        app.remove_from_workspace(1);
        assert!(app.find(1).is_some());
    }
}
