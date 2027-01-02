//! Preview and explicitly select a built-in or imported vector design. Paths, content and
//! per-session activation never become startup preferences.
pub(super) mod dashboards;
mod editor;
mod preview;
use super::{Desktop, Page, records::Job, ui::*};
use crate::overlay::profile::{Design, Profile};
use crate::{overlay, platform, templates::Template};
use dashboards::Dashboard;
use gpui::{Context, Div, div, prelude::*};
use std::sync::Arc;

pub(super) struct Designs {
    pub(super) companion: Option<super::dashboard::Companion>,
    pub(super) companion_menu: bool,
    editor: editor::Editor,
    pictures: preview::Pictures,
    dashboards_open: bool,
    notes_open: bool,
    imported: Option<Arc<Template>>,
    dashboard: Option<Dashboard>,
    preview: bool,
    live: bool,
    pending: Option<Profile>,
    scale: f32,
    #[cfg(windows)]
    window: Option<overlay::layered::FloatingHud>,
}

impl Default for Designs {
    fn default() -> Self {
        Self {
            companion: None,
            companion_menu: false,
            editor: Default::default(),
            pictures: Default::default(),
            dashboards_open: false,
            notes_open: false,
            imported: None,
            dashboard: None,
            preview: false,
            live: false,
            pending: None,
            scale: 1.0,
            #[cfg(windows)]
            window: None,
        }
    }
}

impl Designs {
    // Changing the external HUD design must not dismiss a separate dashboard.
    fn clear_design(&mut self) {
        *self = Self {
            companion: self.companion.take(),
            ..Self::default()
        };
    }

    pub(super) fn hide(&mut self) {
        #[cfg(windows)]
        {
            self.window = None;
        }
    }

    pub(super) fn show(
        &mut self,
        focused: bool,
        layout: &overlay::Layout,
        values: &overlay::Readout,
        replay: bool,
        #[cfg(windows)] target_corner: Option<[i32; 2]>,
    ) -> anyhow::Result<()> {
        #[cfg(windows)]
        {
            let mode = if replay {
                overlay::HudMode::Replay
            } else {
                overlay::HudMode::Live
            };
            let template = self
                .imported
                .as_ref()
                .filter(|_| self.live)
                .map(|design| (design, self.scale));
            self.window.get_or_insert_default().show(
                focused,
                layout,
                values,
                template,
                mode,
                target_corner,
            )
        }
    }
}

impl Desktop {
    pub fn preview_dashboard(&mut self, dashboard: Dashboard) -> anyhow::Result<()> {
        self.preview_template(dashboard.template()?);
        self.designs.dashboard = Some(dashboard);
        Ok(())
    }

    /// Review a file without changing the current editor settings or enabling the HUD.
    pub fn preview_design(&mut self, design: Design) {
        match design {
            Design::Tiles(template) => self.preview_template(template),
            Design::Editable(mut profile) => {
                profile.layout.keep_monitor(&self.prefs.layout);
                self.designs.editor = Default::default();
                self.designs.pending = Some(profile);
                self.select_page(Page::Overlay);
            }
        }
    }

    /// Read-only preview. Replacing a design always revokes activation of the previous one.
    pub fn preview_template(&mut self, design: Template) {
        self.designs.clear_design();
        self.designs.imported = Some(Arc::new(design));
        self.designs.preview = true;
        self.select_page(Page::Overlay);
    }

    pub(super) fn apply_design(&mut self) {
        if let Some(profile) = self.designs.pending.take() {
            self.prefs.layout = profile.layout;
            self.designs.clear_design();
            self.inform(self.prefs.language.text("Layout applied."));
        }
    }

    fn cancel_design(&mut self) {
        // Do not let Undo carry an imported layout back into the ordinary editor.
        self.designs.pending = None;
        self.designs.editor = Default::default();
    }

    pub(super) fn design_editor(&mut self, cx: &mut Context<Self>, v: &overlay::Readout) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        if let Some(pending) = &self.designs.pending {
            let mut review = card(p).child(
                row()
                    .flex_wrap()
                    .child(heading(lang.text("Review imported layout"), p))
                    .child(label(
                        lang.message("{} metrics", [pending.visible.to_string()]),
                        13.,
                        p.muted,
                    )),
            );
            if let Some(count) = pending.omitted {
                review = review.child(label(lang.message("{} rows omitted", [count.to_string()]), 13., p.gold))
                    .child(label(lang.text("Supported CapFrameX rows keep their colors. Average rows show current readings in the editor. Groups, custom formats and unsupported rows are omitted."), 13., p.muted));
            }
            return col()
                .gap(px(12.))
                .child(
                    review
                        .child(label(
                            lang.text("Apply replaces the current editor layout."),
                            13.,
                            p.muted,
                        ))
                        .child(
                            row()
                                .child(button(
                                    "apply-design",
                                    lang.text("Apply to editor"),
                                    true,
                                    true,
                                    cx,
                                    Self::apply_design,
                                ))
                                .child(button(
                                    "cancel-design",
                                    lang.text("Cancel"),
                                    false,
                                    true,
                                    cx,
                                    Self::cancel_design,
                                )),
                        ),
                )
                .child(self.layout_editor(cx, v));
        }
        let preview = self.designs.preview && self.designs.imported.is_some();
        let mut tabs = row().flex_wrap().child(button(
            "edit-layout",
            lang.text("Editor"),
            !preview,
            true,
            cx,
            |app| {
                app.designs.preview = false;
            },
        ));
        if self.designs.imported.is_some() {
            tabs = tabs.child(button(
                "view-design",
                lang.text("Design"),
                preview,
                true,
                cx,
                |app| {
                    app.designs.preview = true;
                },
            ));
        }
        if self.designs.live {
            tabs = tabs.child(label(lang.text("Design in use"), 13., p.green));
        }
        tabs = tabs
            .child(fold(
                "choose-dashboard",
                lang.text("Dashboards"),
                self.designs.dashboards_open,
                cx,
                |app| {
                    app.designs.dashboards_open = !app.designs.dashboards_open;
                },
            ))
            .child(div().flex_1())
            .child(button_with_context(
                "import-design",
                lang.text("Import design…"),
                false,
                !self.jobs.busy(),
                cx,
                |app, cx| {
                    app.pick(platform::Pick::Data, cx, |app, path| {
                        app.jobs.push(Job::Template(path));
                    });
                },
            ));
        if !preview {
            tabs = tabs.child(button(
                "export-layout",
                lang.text("Export layout"),
                false,
                !self.jobs.busy(),
                cx,
                |app| {
                    app.jobs.push(Job::Layout(
                        app.prefs.recordings.join("Exports"),
                        app.prefs.layout.clone(),
                    ));
                },
            ));
        }

        let mut studio = col().gap(px(12.)).child(tabs);
        if self.designs.dashboards_open {
            let mut choices = row().flex_wrap();
            for (i, dashboard) in Dashboard::ALL.into_iter().enumerate() {
                choices = choices.child(
                    button(
                        ("dashboard", i),
                        lang.text(dashboard.name()),
                        self.designs.dashboard == Some(dashboard),
                        true,
                        cx,
                        move |app| {
                            if let Err(error) = app.preview_dashboard(dashboard) {
                                app.fail(error);
                            }
                        },
                    )
                    .aria_description(lang.text(dashboard.hint()))
                    .tooltip(tip(lang.text(dashboard.hint()))),
                );
            }
            studio = studio.child(choices);
        }
        let Some(design) = self.designs.imported.clone().filter(|_| preview) else {
            return studio.child(self.layout_editor(cx, v));
        };
        let hint = self.designs.dashboard.map_or(
            "Uses the editor’s position and monitor. The preview shrinks to fit. Turn on External overlay for a floating window.",
            Dashboard::hint,
        );
        let mut panel = card(p)
            .child(heading(design.name.clone(), p))
            .child(toggle(
                "use-design",
                lang.text("Use this design for this session"),
                self.designs.live,
                true,
                cx,
                |app, active| app.designs.live = active,
            ))
            .child(editor::slider(
                "design-size",
                lang.text("Size"),
                self.designs.scale,
                (0.25..=3., 0.01, "×"),
                cx,
                |app, value| app.designs.scale = value,
            ))
            .child(label(lang.text(hint), 13., p.muted))
            .child(self.designs.pictures.template(
                &self.prefs.layout,
                v,
                &design,
                self.designs.scale,
                p,
            ));
        if !design.warnings.is_empty() {
            panel = panel.child(label(lang.text("Design notes"), 14., p.gold));
            let expanded = self.designs.notes_open;
            let limit = if expanded { design.warnings.len() } else { 6 };
            for note in design.warnings.iter().take(limit) {
                panel = panel.child(label(note, 13., p.muted));
            }
            if design.warnings.len() > 6 {
                let caption = if expanded {
                    lang.text("Show fewer notes").to_owned()
                } else {
                    format!("{} more notes", design.warnings.len() - 6)
                };
                panel = panel.child(button("design-notes", caption, false, true, cx, |app| {
                    app.designs.notes_open = !app.designs.notes_open
                }));
            }
        }
        studio.child(panel.child(row().child(button(
            "remove-design",
            lang.text("Remove design"),
            false,
            true,
            cx,
            |app| app.designs.clear_design(),
        ))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw_preview(app: &mut Desktop) {
        let mut test = gpui::TestAppContext::builder().with_seed(0).build();
        let desktop = test.new(|_| std::mem::take(app));
        desktop.update(&mut test, |state, cx| {
            begin_frame(Palette::new(crate::desktop::Appearance::Dark), cx);
            let _ = state.design_editor(cx, &overlay::Readout::default());
            *app = std::mem::take(state);
        });
        test.quit();
        test.run_until_parked();
    }

    #[test]
    fn editing_a_review_only_changes_preferences_after_apply() {
        let mut app = Desktop::default();
        let original = app.prefs.layout.clone();
        let review = || {
            overlay::profile::decode(
                &include_bytes!("../../../fixtures/synthetic/layouts/rows.json")[..],
            )
            .unwrap()
        };
        app.preview_design(review());
        app.edit_layout().scale = 2.25;
        app.cancel_design();
        assert_eq!(app.prefs.layout, original);
        app.preview_design(review());
        app.edit_layout().scale = 2.5;
        assert_eq!(app.prefs.layout, original);
        app.apply_design();
        assert_eq!(app.prefs.layout.scale, 2.5);
        assert!(app.designs.pending.is_none());
        assert!(!app.live.hud && !app.live.busy() && !app.jobs.busy());
    }

    #[test]
    fn bundled_dashboards_preview_offline_and_never_activate_themselves() {
        let mut app = Desktop::default();
        let previous = app.prefs.layout.clone();
        for dashboard in Dashboard::ALL {
            let template = dashboard.template().unwrap();
            assert_eq!(template.name, dashboard.name());
            // The reader explains the rolling window and the definition of
            // the series median. Nothing in a built-in design may be omitted.
            assert!(
                template.warnings.iter().all(|note| {
                    note.starts_with("Only the most recent frames")
                        || note.starts_with("The run history")
                }),
                "{dashboard:?} {:?}",
                template.warnings
            );
            assert_eq!(template.size().x, 440.0);
            app.preview_dashboard(dashboard).unwrap();
            assert_eq!(app.designs.dashboard, Some(dashboard));
            draw_preview(&mut app);
            assert!(app.designs.preview && !app.designs.live);
            assert!(!app.live.hud && !app.live.busy() && !app.jobs.busy());
            assert!(!app.live.sensors && !app.live.hwinfo && !app.live.logical_cpu);
            assert_eq!(app.prefs.layout, previous);
            // Changing the design revokes activation even after explicit opt-in.
            app.designs.live = true;
        }
    }

    #[test]
    fn importing_rows_leaves_preferences_and_hud_untouched() {
        check_row_preferences(include_bytes!(
            "../../../fixtures/synthetic/layouts/rows.json"
        ));
    }

    #[test]
    #[ignore = "requires fixtures/overlay-templates"]
    fn compatibility_row_preferences() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fixtures/overlay-templates/OverlayEntryConfiguration_0.json");
        check_row_preferences(&std::fs::read(path).unwrap());
    }

    fn check_row_preferences(input: &[u8]) {
        let mut app = Desktop::default();
        let original = app.prefs.layout.clone();
        app.preview_design(overlay::profile::decode(input).unwrap());
        draw_preview(&mut app);
        assert!(app.designs.pending.is_some());
        assert_eq!(app.prefs.layout, original);
        assert!(!app.live.hud && !app.live.busy() && !app.jobs.busy());
    }
    #[test]
    fn design_import_is_an_offline_preview_even_after_replacement() {
        check_offline_preview(include_bytes!(
            "../../../fixtures/synthetic/layouts/strip.json"
        ));
    }

    #[test]
    #[ignore = "requires fixtures/overlay-templates"]
    fn compatibility_offline_preview() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fixtures/overlay-templates/OLED-Minimal.json");
        check_offline_preview(&std::fs::read(path).unwrap());
    }

    fn check_offline_preview(input: &[u8]) {
        let design = crate::templates::read(input).unwrap();
        let mut app = Desktop::default();
        app.preview_template(design.clone());
        assert_eq!(app.page, Page::Overlay);
        assert!(app.designs.preview);
        assert!(!app.live.hud);
        assert!(!app.designs.live);
        app.designs.live = true;
        app.preview_template(design);
        assert!(!app.designs.live);
        draw_preview(&mut app);
        assert!(!app.live.busy() && !app.jobs.busy());
    }
}
