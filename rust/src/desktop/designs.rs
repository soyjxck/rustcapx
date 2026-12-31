//! Preview and explicitly select a built-in or imported vector design. Paths, content and
//! per-session activation never become startup preferences.
pub(super) mod dashboards;
use super::{Desktop, Page, records::Job, theme::*};
use crate::overlay::profile::{Design, Profile};
use crate::{overlay, platform, templates::Template};
use dashboards::Dashboard;
use egui::{Align, Context, Layout, Margin, RichText, Ui};
use std::sync::Arc;

pub(super) struct Designs {
    pub(super) companion: Option<super::dashboard::Companion>,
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
        ctx: &Context,
        layout: &overlay::Layout,
        values: &overlay::Readout,
        replay: bool,
        #[cfg(windows)] target_corner: Option<[i32; 2]>,
    ) -> anyhow::Result<()> {
        let mode = if replay {
            overlay::HudMode::Replay
        } else {
            overlay::HudMode::Live
        };
        if ctx.embed_viewports() {
            self.hide();
            return Ok(());
        }
        let template = self
            .imported
            .as_ref()
            .filter(|_| self.live)
            .map(|design| (design, self.scale));
        #[cfg(windows)]
        {
            self.window.get_or_insert_default().show(
                ctx,
                layout,
                values,
                template,
                mode,
                target_corner,
            )
        }
        #[cfg(not(windows))]
        {
            overlay::show_with_mode(
                ctx,
                layout,
                values,
                template.map(|(t, scale)| (t.as_ref(), scale)),
                mode,
            );
            Ok(())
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

    pub(super) fn design_editor(&mut self, ui: &mut Ui, v: &overlay::Readout) {
        let pal = colors(ui);
        if let Some(pending) = &mut self.designs.pending {
            let mut apply = false;
            let mut cancel = false;
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    section(ui, "Review imported layout");
                    badge(ui, &format!("{} metrics", pending.visible), pal.neutral);
                    if let Some(count) = pending.omitted {
                        badge(ui, &format!("{count} rows omitted"), pal.gold);
                    }
                });
                if pending.omitted.is_some() {
                    small(ui, "Converted supported CapFrameX rows and colors. Grouping, custom formats and unsupported rows are omitted.");
                }
                small(ui, "Apply replaces the current editor layout. Choose Save layout to keep it after exit.");
                ui.horizontal(|ui| {
                    apply = ui.add(action(ui, "Apply to editor")).clicked();
                    cancel = ui.button("Cancel").clicked();
                });
                overlay::editor(ui, &mut pending.layout, v);
            });
            if apply {
                self.prefs.layout = pending.layout.clone();
                self.designs.clear_design();
                self.inform("Layout applied to this session.");
            } else if cancel {
                self.designs.pending = None;
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if option(ui, "Editor", !self.designs.preview).clicked() {
                self.designs.preview = false;
            }
            if self.designs.imported.is_some()
                && option(ui, "Design", self.designs.preview).clicked()
            {
                self.designs.preview = true;
            }
            if self.designs.live {
                badge(ui, "Design in use", pal.alternate);
            }
            ui.menu_button("Dashboards", |ui| {
                for dashboard in Dashboard::ALL {
                    if ui
                        .button(dashboard.name())
                        .on_hover_text(dashboard.hint())
                        .clicked()
                    {
                        if let Err(error) = self.preview_dashboard(dashboard) {
                            self.fail(error);
                        }
                        ui.close();
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(!self.jobs.busy(), secondary("Import design…"))
                    .clicked()
                {
                    match self.picker(platform::open_file) {
                        Ok(Some(p)) => self.jobs.push(Job::Template(p)),
                        Ok(None) => (),
                        Err(e) => self.fail(e),
                    }
                }
                if !self.designs.preview
                    && ui
                        .add_enabled(!self.jobs.busy(), secondary("Export layout"))
                        .on_hover_text("Save an editable layout JSON in the Exports folder")
                        .clicked()
                {
                    self.jobs.push(Job::Layout(
                        self.prefs.recordings.join("Exports"),
                        self.prefs.layout.clone(),
                    ));
                }
            });
        });
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let Some(design) = self.designs.imported.as_ref().filter(|_| self.designs.preview) else {
                overlay::editor(ui, &mut self.prefs.layout, v);
                return;
            };
            section(ui, &design.name);
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.designs.live, "Use this design for this session");
                ui.separator();
                ui.label("Size");
                ui.add(egui::Slider::new(&mut self.designs.scale, 0.25..=3.0).fixed_decimals(2).suffix("×"));
            });
            if let Some(dashboard) = self.designs.dashboard {
                small(ui, dashboard.hint());
            } else {
                small(ui, "Uses the editor’s position and monitor. The preview shrinks to fit. Turn on External overlay for a floating window.");
            }
            let bounds = design.size();
            let margin = 16.;
            let fit = ((ui.available_width() - 2. * margin) / bounds.x).min(340. / bounds.y);
            let scale = self.designs.scale.min(fit).max(crate::templates::MIN_SCALE);
            egui::Frame::new().fill(pal.base).corner_radius(8).inner_margin(Margin::same(margin as i8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                // Some designs are narrower than their labels. Let the template handle clipping.
                ui.with_layout(Layout::top_down(Align::Center), |ui| design.draw(ui, v, scale));
            });
            if !design.warnings.is_empty() {
                ui.label(RichText::new("Design notes").color(pal.gold).strong());
                for line in design.warnings.iter().take(6) {
                    small(ui, line);
                }
                if design.warnings.len() > 6 {
                    ui.collapsing(format!("{} more notes", design.warnings.len() - 6), |ui| {
                        for line in &design.warnings[6..] {
                            small(ui, line);
                        }
                    });
                }
            }
            if ui.button("Remove design").clicked() {
                self.designs.clear_design();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_dashboards_preview_offline_and_never_activate_themselves() {
        let mut app = Desktop::default();
        let previous = app.prefs.layout.clone();
        let ctx = Context::default();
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
            let _ = ctx.run(Default::default(), |ctx| app.draw(ctx));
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
        let _ = Context::default().run(Default::default(), |ctx| app.draw(ctx));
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
        let ctx = Context::default();
        let _ = ctx.run(Default::default(), |ctx| app.draw(ctx));
        assert!(!app.live.busy() && !app.jobs.busy());
    }
}
