use super::{Desktop, Page, records::*, settings::path_row, theme::*};
use egui::{Align, Context, Label, Layout, RichText, TextEdit, Ui};
use std::path::PathBuf;
use std::sync::Arc;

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

impl Desktop {
    pub(super) fn library_page(&mut self, ui: &mut Ui) {
        let pal = colors(ui);
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                section(ui, "Open records");
                badge(ui, &self.records.len().to_string(), pal.neutral);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(action(ui, "Open file…")).clicked() {
                        self.open_dialog();
                    }
                    if self.pins.len() >= 2
                        && ui
                            .add(secondary(&format!("Compare pinned ({})", self.pins.len())))
                            .clicked()
                    {
                        self.pacer.comparing = false;
                        self.navigate(Page::Compare);
                    }
                });
            });
            small(
                ui,
                "Drop CSV or JSON files into any view. Editing always creates a separate copy.",
            );
            let mut select = None;
            let mut close = None;
            let mut details = None;
            let mut toggle = None;
            for r in self.records.iter().rev() {
                ui.separator();
                ui.push_id(r.id, |ui| {
                    ui.horizontal(|ui| {
                        let label = display_name(&r.data);
                        let active = r.id == self.current.record;
                        let target = Selection {
                            record: r.id,
                            run: if active {
                                self.current.run
                            } else {
                                primary(&r.data)
                            },
                        };
                        let width = ui.available_width();
                        ui.allocate_ui_with_layout(
                            egui::vec2((width - 338.).max(192.), 0.),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width((width - 338.).max(192.));
                                ui.spacing_mut().item_spacing.y = 5.;
                                ui.horizontal(|ui| {
                                    dot(ui, if active { pal.good } else { pal.muted });
                                    let style = RichText::new(label)
                                        .size(16.)
                                        .color(if active { pal.trace } else { pal.text })
                                        .strong();
                                    if ui
                                        .add(
                                            Label::new(style)
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(label)
                                        .clicked()
                                    {
                                        select = Some(target);
                                    }
                                });
                                let count = r.data.runs.len();
                                let total = r
                                    .data
                                    .runs
                                    .iter()
                                    .map(|run| run.frames.len())
                                    .sum::<usize>();
                                let info = if r.prior_version {
                                    "Earlier snapshot".to_owned()
                                } else if r.example {
                                    "Includes synthetic data".to_owned()
                                } else if let Some(p) = &r.path {
                                    format_path(p)
                                } else {
                                    "In memory".to_owned()
                                };
                                let state = if r.unsaved { "Unsaved  ·  " } else { "" };
                                ui.add(
                                    Label::new(
                                        RichText::new(format!(
                                            "{state}{count} run{}  ·  {total} frames  ·  {info}",
                                            if count == 1 { "" } else { "s" }
                                        ))
                                        .color(pal.muted)
                                        .size(13.),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(
                                    r.path
                                        .as_ref()
                                        .map_or_else(|| info.clone(), |p| p.display().to_string()),
                                );
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if r.id != 1
                                && !r.unsaved
                                && ui
                                    .button("Close")
                                    .on_hover_text("Remove from the workspace only")
                                    .clicked()
                            {
                                close = Some(r.id);
                            }
                            if r.unsaved
                                && ui
                                    .add_enabled(!self.jobs.writing(), secondary("Discard…"))
                                    .on_hover_text("Discard this unsaved workspace copy only")
                                    .clicked()
                            {
                                self.discard_record = Some(r.id);
                            }
                            if ui.button("Edit").clicked() {
                                details = Some(EditDetails {
                                    id: r.id,
                                    title: r.data.title.clone(),
                                    comment: r.data.comment.clone(),
                                    cpu: r.data.cpu.clone(),
                                    gpu: r.data.gpu.clone(),
                                });
                            }
                            let pinned = self.pins.contains(&target);
                            let verb = if pinned { "Pinned" } else { "Pin" };
                            let title = if r.data.runs.len() == 1 {
                                verb.to_owned()
                            } else {
                                format!("{verb} run {}", target.run + 1)
                            };
                            if option(ui, &title, pinned)
                                .on_hover_text(
                                    "Toggle this run in Compare. The first pin is the baseline.",
                                )
                                .clicked()
                            {
                                toggle = Some(target);
                            }
                            if ui.button("View").clicked() {
                                select = Some(target);
                            }
                        });
                    });
                });
            }
            if let Some(s) = toggle {
                self.pin(s);
            }
            if let Some(s) = select {
                self.select(s);
                self.navigate(Page::Analysis);
            }
            if let Some(id) = close {
                self.remove_from_workspace(id);
            }
            if let Some(details) = details {
                self.edit_dialog = Some(details);
            }
        });
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let idle = !self.jobs.busy() && !self.live.busy();
            if ui.add_enabled_ui(idle, |ui| {
                path_row(ui, "Save recordings to", Some(&self.prefs.recordings), "Change…")
            }).inner {
                self.choose_folder();
                return;
            }
            ui.separator();
            let save = &self.prefs.recordings;
            let folder = self.library.folder(save);
            let browse = if folder == save {
                ui.horizontal_wrapped(|ui| {
                    let pick = ui.add_enabled(idle, secondary("Browse…")).clicked();
                    small(ui, "Browse older CapFrameX JSON or CSV recordings without changing the save folder.");
                    pick
                }).inner
            } else {
                ui.add_enabled_ui(idle, |ui| {
                    path_row(ui, "Browsing this session", Some(folder), "Browse…")
                }).inner
            };
            if browse {
                match self.picker(crate::platform::select_folder) {
                    Ok(Some(folder)) => {
                        if folder == self.prefs.recordings {
                            self.library.clear();
                        } else {
                            self.library.browse(folder);
                        }
                        self.refresh_library();
                    }
                    Ok(None) => {}
                    Err(error) => self.fail(error),
                }
                return;
            }
            let actions = self.library.show(ui, idle, save);
            if !actions.open.is_empty() {
                self.enqueue_paths(actions.open);
            } else if actions.refresh {
                self.refresh_library();
            }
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

    pub(super) fn discard_prompt(&mut self, ctx: &Context, id: Id) {
        let Some(r) = self.find(id).filter(|r| r.unsaved && r.id != 1) else {
            self.discard_record = None;
            return;
        };
        let mut discard = false;
        let mut cancel = false;
        let modal=egui::Modal::new("discard_copy".into()).frame(panel_frame(for_context(ctx))).show(ctx,|ui|{
            ui.set_width(410.);
            section(ui,"Discard this unsaved record?");
            ui.add(Label::new(RichText::new(display_name(&r.data)).strong().color(for_context(ctx).gold)).truncate());
            small(ui,"Only this workspace copy will be lost. Files on disk and other records will stay unchanged.");
            ui.horizontal(|ui|{
                cancel=ui.add(action(ui, "Keep record")).clicked();
                discard=ui.add_enabled(!self.jobs.writing(), secondary("Discard record")).clicked();
            });
        });
        if discard {
            self.remove_from_workspace(id);
        }
        if discard || cancel || modal.should_close() {
            self.discard_record = None;
        }
    }

    pub(super) fn edit_prompt(&mut self, ctx: &Context) {
        let mut save = false;
        let mut cancel = false;
        let EditDetails {
            id,
            title,
            comment,
            cpu,
            gpu,
        } = self.edit_dialog.as_mut().expect("editing a record");
        let modal = egui::Modal::new("record_details".into())
            .frame(panel_frame(for_context(ctx)))
            .show(ctx, |ui| {
                ui.set_width(456.);
                section(ui, "Edit a copy");
                small(ui, "Title");
                ui.add(field(title).desired_width(f32::INFINITY).char_limit(256));
                ui.horizontal_wrapped(|ui| {
                    small(ui, "Hardware labels");
                    if let Some(snapshot) = &self.machine {
                        if !snapshot.cpu.is_empty() && ui.small_button("Use this CPU").clicked() {
                            cpu.clone_from(&snapshot.cpu);
                        }
                        for name in &snapshot.gpus {
                            if ui.small_button(format!("Use {name}")).clicked() {
                                gpu.clone_from(name);
                            }
                        }
                    }
                });
                ui.add(
                    field(cpu)
                        .hint_text("CPU")
                        .desired_width(f32::INFINITY)
                        .char_limit(256),
                );
                ui.add(
                    field(gpu)
                        .hint_text("GPU")
                        .desired_width(f32::INFINITY)
                        .char_limit(256),
                );
                small(ui, "Comment");
                ui.add(
                    TextEdit::multiline(comment)
                        .margin(egui::Margin::symmetric(10, 6))
                        .desired_width(f32::INFINITY)
                        .desired_rows(4)
                        .char_limit(8192),
                );
                small(
                    ui,
                    "Comments stay in the local record and are omitted from summary exports.",
                );
                ui.horizontal(|ui| {
                    save = ui
                        .add_enabled(!title.trim().is_empty(), action(ui, "Create copy"))
                        .clicked();
                    cancel = ui.add(secondary("Cancel")).clicked();
                });
            });
        let id = *id;
        if save {
            let EditDetails {
                title,
                comment,
                cpu,
                gpu,
                ..
            } = self.edit_dialog.take().unwrap();
            if let Some(r) = self.find(id) {
                let mut data = (*r.data).clone();
                let synthetic = r.example;
                data.title = title.trim().to_string();
                crate::edit::set_comment(&mut data, comment);
                data.cpu = cpu.trim().to_owned();
                data.gpu = gpu.trim().to_owned();
                self.insert(data, None, true, synthetic);
                self.inform("Edited copy ready. Save a copy to keep it.");
            }
        } else if cancel
            || (modal.should_close()
                && self.edit_dialog.as_ref().is_some_and(|draft| {
                    self.find(draft.id).is_some_and(|r| {
                        draft.title == r.data.title
                            && draft.comment == r.data.comment
                            && draft.cpu == r.data.cpu
                            && draft.gpu == r.data.gpu
                    })
                }))
        {
            self.edit_dialog = None;
        }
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

    pub(super) fn export_prompt(&mut self, ctx: &Context) {
        let pal = for_context(ctx);
        let Some(mut dialog) = self.export_dialog.take() else {
            return;
        };
        let source = &dialog.source;
        let unchanged = dialog.selection == self.current && dialog.page == self.page;
        let mut requested = None;
        let mut screenshot = false;
        let mut cancel = false;
        let mut folder = false;
        let modal = egui::Modal::new("export".into()).frame(panel_frame(for_context(ctx))).show(ctx, |ui| {
            ui.set_width(508.);
            section(ui, "Export record");
            ui.add(Label::new(RichText::new(display_name(source)).color(pal.trace)).truncate());
            ui.horizontal_wrapped(|ui| {
                badge(ui, timing_label(dialog.timing), pal.neutral);
                small(ui, format!("Run {} of {}", dialog.selection.run+1, source.runs.len()));
                if dialog.example {
                    badge(ui, "Includes synthetic data", pal.gold);
                }
            });
            small(ui, "Summaries include all runs in this record. Save a selection or combine pinned runs first to export a subset.");
            ui.checkbox(&mut dialog.labels, "Include names, hardware and date in summary reports");
            ui.separator();
            for (output, description) in [
                (Output::Html, "Standalone charts and measurements for sharing"),
                (Output::Summary, "One spreadsheet row per run"),
                (Output::Json, "Structured metrics for other tools"),
                (Output::Frames, "Selected run only. Review raw identifiers before sharing."),
                (Output::Sensors, "Selected run only. Includes all local sensor labels."),
                (Output::Archive, "Full RustCap record with comments, hardware and identifiers."),
            ] {
                ui.horizontal(|ui| {
                    if ui.add_sized([162., 33.], secondary(output.label())).clicked() {
                        requested = Some(output);
                    }
                    ui.add(
                        Label::new(
                            RichText::new(description)
                                .size(13.)
                                .color(if matches!(output, Output::Frames | Output::Sensors | Output::Archive) { pal.gold } else { pal.muted }),
                        )
                        .wrap(),
                    );
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                screenshot = ui.add_enabled_ui(unchanged && self.screenshot.is_none(), |ui| ui.add_sized([162., 33.], secondary("Window PNG"))).inner.clicked();
                ui.add(Label::new(RichText::new("Includes all visible labels and paths in this window.").size(13.).color(pal.gold)).wrap());
            });
            if !unchanged {
                ui.colored_label(pal.gold,"The workspace changed. This export still uses the original selection.");
            }
            folder = ui.add_enabled_ui(!self.live.busy(),|ui|path_row(ui, "Output folder", Some(&dialog.folder), "Choose…")).inner;
            if ui.button("Cancel").clicked() {
                cancel = true;
            }
        });
        if screenshot {
            self.request_screenshot(dialog.folder);
            ctx.request_repaint();
        } else if let Some(output) = requested {
            self.jobs.push(Job::Export(
                output,
                dialog.folder,
                dialog.source,
                dialog.selection.run,
                dialog.timing,
                dialog.labels,
            ));
        } else if !cancel && !modal.should_close() {
            if folder {
                match self.picker(crate::platform::select_folder) {
                    Ok(Some(path)) => dialog.folder = path,
                    Ok(None) => {}
                    Err(e) => self.fail(e),
                }
            }
            self.export_dialog = Some(dialog);
        }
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
        app.start_export();
        let next = app.export_dialog.as_ref().unwrap();
        assert!(!next.labels);
        assert_eq!(next.folder, root.join("Exports"));
        assert_eq!(next.source.title, "B");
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
        app.remove_from_workspace(draft);
        assert_eq!(app.current.record, keep);
        assert!(app.selected().unsaved && app.pins.is_empty() && !app.jobs.busy());
        app.remove_from_workspace(1);
        assert!(app.find(1).is_some());
    }
}
