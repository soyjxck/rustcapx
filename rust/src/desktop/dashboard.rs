//! Large view and a session-only companion share the existing capture and replay clocks.
//! Only an explicit display selection opens a separate, non-topmost desktop window.

use super::{Desktop, Page, theme::*};
use crate::overlay::monitors::{Choice, INTERVAL, Monitors, Stage};
use crate::{model::Timing, overlay::Readout, plots};
use egui::{
    Align, CentralPanel, Context, Frame, Layout, Margin, Pos2, Rect, Ui, ViewportBuilder,
    ViewportClass, ViewportCommand, ViewportId, vec2,
};

pub(super) struct Companion {
    display: Choice,
    placed: Option<Stage>,
    attempts: u8,
}

impl Companion {
    fn new(display: Choice) -> Self {
        Self {
            display,
            placed: None,
            attempts: 0,
        }
    }

    // Leave room for the desktop edges and taskbar. Coordinates here are physical
    // pixels, including negative origins to the left of or above the main display.
    fn bounds(stage: Stage) -> Rect {
        let origin = Pos2::from(stage.corner.map(|v| v as f32));
        let inset = (stage.extent() * 0.06).round();
        Rect::from_min_size(origin + inset, stage.extent() - inset * 2.)
    }

    fn show(&mut self, ctx: &Context, app: &Desktop, stage: Stage) -> bool {
        let bounds = Self::bounds(stage);
        let scale = stage.scale * ctx.zoom_factor();
        let visible = self.placed == Some(stage);
        let builder = ViewportBuilder::default()
            .with_title("RustCapX Companion")
            .with_active(false)
            .with_visible(visible)
            .with_decorations(false)
            .with_resizable(false)
            .with_drag_and_drop(false)
            .with_position(bounds.min / scale)
            .with_inner_size(bounds.size() / scale);
        let id = ViewportId::from_hash_of("RustCapX Companion");
        ctx.show_viewport_immediate(id, builder, |child, class| {
            if class == ViewportClass::Embedded
                || child
                    .input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape))
            {
                return false;
            }
            let info = child.input(|i| i.viewport().clone());
            if info.minimized == Some(true) {
                return true;
            }
            // The backend converts commands using the window's *current* DPI.
            // Check again after a move across displays before showing any data.
            let pixels = child.pixels_per_point();
            let placed = info.outer_rect.is_some_and(|rect| {
                (rect.min * pixels).distance(bounds.min) <= 3.
                    && (rect.size() * pixels - bounds.size()).length() <= 4.
            });
            if !placed {
                self.placed = None;
                self.attempts += 1;
                if visible {
                    child.send_viewport_cmd(ViewportCommand::Visible(false));
                }
                child.send_viewport_cmd(ViewportCommand::OuterPosition(bounds.min / pixels));
                child.send_viewport_cmd(ViewportCommand::InnerSize(bounds.size() / pixels));
                child.request_repaint_after_for(
                    std::time::Duration::from_millis(50),
                    ViewportId::ROOT,
                );
                return true;
            }
            self.attempts = 0;
            self.placed = Some(stage);
            if !visible {
                child.request_repaint_of(ViewportId::ROOT);
            }
            app.dashboard(child, true) == DashboardAction::None
        })
    }
}

#[derive(Default, PartialEq)]
enum DashboardAction {
    #[default]
    None,
    Close,
    Stop,
}

impl Desktop {
    pub(super) fn companion_open(&self) -> bool {
        self.designs.companion.is_some()
    }

    pub(super) fn update_companion(&mut self, ctx: &Context) {
        let lang = self.prefs.language;
        let Some(mut companion) = self.designs.companion.take() else {
            return;
        };
        // Never redirect a disconnected display to the game, even when a
        // different screen of the same model remains connected.
        let monitors = Monitors::watch(ctx);
        let Some(monitor) = monitors
            .find(&companion.display)
            .filter(|m| m.choice() == companion.display)
        else {
            if !self.notice.as_ref().is_some_and(|notice| notice.error) {
                self.inform(
                    lang.text("Companion closed because the selected display disconnected."),
                );
            }
            ctx.request_repaint();
            return;
        };
        if ctx.embed_viewports() || companion.attempts >= 8 {
            if !self.notice.as_ref().is_some_and(|notice| notice.error) {
                self.inform(
                    lang.text("Could not place the companion. Use Large view in this window."),
                );
            }
            ctx.request_repaint();
            return;
        }
        if companion.show(ctx, self, monitor.stage) {
            self.designs.companion = Some(companion);
            ctx.request_repaint_after(INTERVAL);
        } else {
            ctx.request_repaint();
        }
    }

    fn companion_menu(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        let label = if self.companion_open() {
            lang.text("Companion on")
        } else {
            lang.text("Companion")
        };
        ui.menu_button(label, |ui| {
            ui.set_min_width(310.);
            section(ui, lang.text("Second display"));
            if self.companion_open() && ui.button(lang.text("Close companion")).clicked() {
                self.designs.companion = None;
                ui.close();
                return;
            }
            if ui.ctx().embed_viewports() {
                small(ui, lang.text("Use Large view in this window."));
                return;
            }
            ui.ctx().request_repaint_after(INTERVAL);
            let monitors = Monitors::watch(ui.ctx());
            let lines = monitors.lines();
            if lines.len() < 2 {
                small(
                    ui,
                    lang.text("Connect a second display or use Large view in this window."),
                );
                return;
            }
            small(ui, lang.text("Choose a display away from the fullscreen game."));
            for (line, monitor) in lines {
                let display = monitor.choice();
                let selected = self
                    .designs
                    .companion
                    .as_ref()
                    .is_some_and(|c| c.display == display);
                if ui.selectable_label(selected, line).clicked() {
                    self.designs.companion = Some(Companion::new(display));
                    ui.ctx().request_repaint();
                    ui.close();
                }
            }
            ui.separator();
            small(
                ui,
                lang.text("Shows monitoring, recordings and replay. Start a session separately in RustCapX."),
            );
        })
        .response
        .on_hover_text(lang.text("Show readings in a separate window for exclusive fullscreen games."));
    }

    pub(super) fn large_view_available(&self) -> bool {
        self.live.busy() || self.hotkeys.is_some()
    }

    pub(super) fn large_view_button(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        if !matches!(self.page, Page::Capture | Page::Overlay) {
            return;
        }
        if ui
            .add_enabled(!self.modal() && self.large_view_available(), secondary(lang.text("Large view")))
            .on_hover_text(lang.text("Fill this window with readings. Move it to a second display and press Esc to return."))
            .on_disabled_hover_text(lang.text("Start monitoring, a recording or replay, or enable global shortcuts first."))
            .clicked()
        {
            self.large_view = true;
            ui.ctx().request_repaint();
        }
        self.companion_menu(ui);
    }

    pub(super) fn draw_large_view(&mut self, ctx: &Context) {
        let action = self.dashboard(ctx, false);
        if action == DashboardAction::Stop {
            self.live.stop();
        }
        if action != DashboardAction::None {
            self.large_view = false;
            ctx.request_repaint();
        }
    }

    fn dashboard(&self, ctx: &Context, companion: bool) -> DashboardAction {
        let lang = self.prefs.language;
        let mut action = DashboardAction::None;
        backdrop(ctx);
        #[cfg(windows)]
        if !companion {
            self.game_media.status_bar(ctx, &|s| lang.text(s));
        }
        CentralPanel::default()
            .frame(Frame::new().inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                let busy = self.live.busy();
                let state = if !busy {
                    lang.text("Ready")
                } else if self.live.replaying() {
                    lang.text("Offline replay")
                } else if self.live.monitoring() {
                    lang.text("Monitoring")
                } else if !self.live.recording() {
                    lang.text("Preparing")
                } else {
                    lang.text("Recording")
                };
                let color = if busy {
                    self.session_color(ui)
                } else {
                    colors(ui).muted
                };
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 42.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        badge(ui, state, color);
                        let status = if !busy {
                            lang.text(self.prefs.source.name()).to_owned()
                        } else if self.live.playback.as_ref().is_some_and(|p| p.ended()) {
                            lang.text("End of replay").to_owned()
                        } else {
                            self.live.status()
                        };
                        heading(
                            ui,
                            &status,
                            if ui.available_width() < 480. {
                                16.
                            } else {
                                22.
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(secondary(if companion {
                                    lang.text("Close")
                                } else {
                                    lang.text("Back")
                                }))
                                .on_hover_text(lang.text("Esc · Return without stopping"))
                                .clicked()
                            {
                                action = DashboardAction::Close;
                            }
                            if !companion
                                && busy
                                && ui
                                    .add(tool(Glyph::Stop, lang.text("Stop"), Tone::Stop))
                                    .clicked()
                            {
                                action = DashboardAction::Stop;
                            }
                        });
                    },
                );
                ui.add_space(8.);
                if !busy {
                    // Keep an explicitly armed window ready between runs. Never
                    // show stale readings from a previous session as live data.
                    ui.add_space(ui.available_height() * 0.3);
                    ui.vertical_centered(|ui| {
                        if self.hotkeys.is_some() {
                            heading(
                                ui,
                                &lang.message(
                                    "{} to start",
                                    [self.prefs.shortcuts.capture.to_string()],
                                ),
                                48.,
                            );
                            small(ui, lang.text("Waiting for the global capture shortcut"));
                        } else {
                            heading(ui, lang.text("Ready for a session"), 36.);
                            small(
                                ui,
                                lang.text("Start monitoring, recording or replay in RustCapX."),
                            );
                        }
                    });
                } else if !self.live.recording() {
                    ui.add_space(ui.available_height() * 0.3);
                    ui.vertical_centered(|ui| {
                        heading(ui, lang.text("Waiting for capture"), 40.);
                    });
                } else {
                    readings(ui, &self.live.readout, companion, lang);
                }
            });
        action
    }
}

fn readings(ui: &mut Ui, data: &Readout, companion: bool, lang: super::language::Language) {
    // The headline is always Present FPS. Keep the low averages and
    // their graph together on the clock selected by the capture pipeline.
    let (clock, intervals) = if data.stats_timing == Timing::Display {
        (lang.text("Display"), &data.display_intervals_ms)
    } else {
        (lang.text("Present"), &data.intervals_ms)
    };
    let metrics = [
        (lang.text("Present FPS").to_owned(), data.fps),
        (
            lang.message("{} 1% low", [clock.to_string()]),
            data.low1_fps,
        ),
        (
            lang.message("{} 0.1% low", [clock.to_string()]),
            data.low01_fps,
        ),
    ];
    let size = (ui.available_height() * 0.18).min(128.);
    ui.columns(3, |columns| {
        for (ui, (label, fps)) in columns.iter_mut().zip(metrics) {
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let width = ui.available_width();
                heading(ui, &label, (width / 10.).clamp(16., 28.));
                let value = number(fps, 1);
                // Keep the text on one line even for four-digit rates.
                let digits = value.chars().count().max(5) as f32;
                heading(ui, &value, size.min(width * 1.35 / digits).max(18.));
            });
        }
    });
    ui.add_space(8.);
    // Only mirror the existing sensor feed. Keep the graph large when there
    // are no hardware readings, or the companion is on a small display.
    if companion
        && ui.available_height() >= 300.
        && ui.available_width() >= 620.
        && [data.gpu_pct, data.gpu_c, data.gpu_w, data.cpu_pct]
            .iter()
            .any(Option::is_some)
    {
        metric_row(
            ui,
            &[
                (
                    lang.text("GPU load"),
                    number(data.gpu_pct, 0),
                    "%",
                    lang.text("GPU utilization"),
                ),
                (
                    lang.text("GPU temperature"),
                    number(data.gpu_c, 0),
                    "°C",
                    lang.text("GPU core temperature"),
                ),
                (
                    lang.text("GPU power"),
                    number(data.gpu_w, 1),
                    "W",
                    lang.text("Reported GPU power"),
                ),
                (
                    lang.text("CPU load"),
                    number(data.cpu_pct, 0),
                    "%",
                    lang.text("Total CPU utilization"),
                ),
            ],
        );
        ui.add_space(8.);
    }
    panel(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            heading(ui, &lang.message("{} intervals", [clock.to_string()]), 22.);
            small(
                ui,
                lang.message("Stutter  {}%", [number(data.stutter_pct, 1)]),
            );
            if let Some(ms) = data.latency_ms {
                small(ui, lang.message("PC latency  {} ms", [number(Some(ms), 1)]));
            }
        });
        if intervals.is_empty() {
            small(ui, lang.text("Waiting for frame events…"));
            return;
        }
        let mut elapsed = 0.;
        let samples: Vec<_> = intervals
            .iter()
            .map(|&ms| {
                elapsed += ms / 1000.;
                (elapsed, ms)
            })
            .collect();
        let height = (ui.available_height() - 12.).max(60.);
        plots::timeline(
            ui,
            "large-view",
            &samples,
            "ms",
            colors(ui).trace,
            height,
            &mut None,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::monitors::simulated::{connect, monitor};
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportCommand};
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn opening_the_display_list_is_offline_and_does_not_open_a_window() {
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        let mut app = Desktop::default();
        app.select_page(Page::Capture);
        let size = vec2(940., 640.);
        // No monitor cache yet. Discovery before opening the menu would panic.
        draw(&ctx, &mut app, size, vec![]);
        connect(
            &ctx,
            &[
                monitor("Main", [0, 0], [1920, 1080], 1.),
                monitor("Studio", [-2560, 0], [2560, 1440], 1.5),
            ],
        );
        click(&ctx, &mut app, "Companion");
        draw(&ctx, &mut app, size, vec![]);
        let labels = draw(&ctx, &mut app, size, vec![]);
        assert!(
            labels
                .iter()
                .any(|(s, _)| s == "Studio  ·  2560 × 1440  ·  left")
        );
        assert!(!app.companion_open() && !app.live.busy() && !app.live.hud);
    }

    #[test]
    fn companion_tracks_replay_while_minimized_and_closes_independently() {
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        let main = monitor("Main", [0, 0], [1920, 1080], 1.);
        let other = monitor("Left", [-2560, -300], [2560, 1440], 1.5);
        let target = Companion::bounds(other.stage);
        let scale = other.stage.scale;
        connect(&ctx, &[main, other.clone()]);
        let mut app = Desktop::default();
        app.designs.companion = Some(Companion::new(other.choice()));
        let observed = Rc::new(RefCell::new((false, Vec::<String>::new())));
        let rendered = Rc::clone(&observed);
        Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let id = viewport.ids.this;
            assert_ne!(id, ViewportId::ROOT);
            assert_eq!(viewport.builder.active, Some(false));
            assert_eq!(viewport.builder.position, Some(target.min / scale));
            assert_ne!(viewport.builder.fullscreen, Some(true));
            let mut input = RawInput {
                viewport_id: id,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, target.size() / scale)),
                ..Default::default()
            };
            let info = input.viewports.entry(id).or_default();
            info.native_pixels_per_point = Some(scale);
            info.outer_rect = Some(Rect::from_min_size(
                target.min / scale,
                target.size() / scale,
            ));
            if rendered.borrow().0 {
                info.events.push(egui::ViewportEvent::Close);
            }
            let frame = ctx.run(input, |ctx| (viewport.viewport_ui_cb)(ctx));
            if viewport.builder.visible == Some(true) {
                rendered.borrow_mut().1 = frame
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                        _ => None,
                    })
                    .collect();
            }
        });
        let pass = |app: &mut Desktop| {
            let mut input = RawInput::default();
            input
                .viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .minimized = Some(true);
            let frame = ctx.run(input, |ctx| app.draw(ctx));
            assert!(
                frame
                    .viewport_output
                    .values()
                    .all(|v| v.commands.iter().all(|cmd| !matches!(
                        cmd,
                        ViewportCommand::Focus
                            | ViewportCommand::Fullscreen(_)
                            | ViewportCommand::OuterPosition(_)
                    )))
            );
        };
        pass(&mut app);
        pass(&mut app);
        let shows = |label: &str| observed.borrow().1.iter().any(|text| text == label);
        assert!(shows("Ready for a session") && !shows("Present FPS"));
        assert!(!app.live.busy() && !app.live.hud && !app.jobs.busy());
        app.preview_playback_at(12.).unwrap();
        app.live.readout.gpu_c = Some(67.);
        for fps in [121.4, 42.7] {
            app.live.readout.fps = Some(fps);
            pass(&mut app);
            assert!(shows("Offline replay") && shows(&format!("{fps:.1}")));
            assert!(shows("GPU temperature") && shows("67") && !app.live.sensors);
            assert!(shows("Close") && !shows("Stop"));
        }
        observed.borrow_mut().0 = true;
        pass(&mut app);
        assert!(!app.companion_open() && app.live.replaying() && !app.live.hud);
    }

    #[test]
    fn companion_never_uses_the_primary_as_a_disconnect_fallback() {
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        connect(&ctx, &[monitor("Main", [0, 0], [1920, 1080], 1.)]);
        let other = monitor("Above", [0, -1080], [1920, 1080], 1.);
        let mut app = Desktop::default();
        app.designs.companion = Some(Companion::new(other.choice()));
        app.preview_dashboard(super::super::Dashboard::Pacing)
            .unwrap();
        assert!(app.companion_open());
        app.preview_playback_at(12.).unwrap();
        draw(&ctx, &mut app, vec2(940., 640.), vec![]);
        assert!(!app.companion_open() && app.live.replaying());
        assert!(app.notice.as_ref().unwrap().text.contains("disconnected"));
    }

    fn draw(
        ctx: &Context,
        app: &mut Desktop,
        size: Vec2,
        events: Vec<Event>,
    ) -> Vec<(String, Rect)> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let frame = ctx.run(input, |ctx| app.draw(ctx));
        assert_eq!(frame.viewport_output.len(), 1);
        for viewport in frame.viewport_output.values() {
            assert!(!viewport.commands.iter().any(|cmd| matches!(
                cmd,
                ViewportCommand::Focus
                    | ViewportCommand::Fullscreen(_)
                    | ViewportCommand::OuterPosition(_)
            )));
        }
        frame
            .shapes
            .iter()
            .filter_map(|s| {
                if let egui::Shape::Text(text) = &s.shape {
                    Some((
                        text.galley.text().to_owned(),
                        s.shape.visual_bounding_rect(),
                    ))
                } else {
                    None
                }
            })
            .collect()
    }

    fn click(ctx: &Context, app: &mut Desktop, button: &str) {
        let size = vec2(940., 640.);
        draw(ctx, app, size, vec![]);
        let labels = draw(ctx, app, size, vec![]);
        let pos = labels
            .iter()
            .find(|(s, _)| s == button)
            .unwrap_or_else(|| panic!("missing {button}: {labels:?}"))
            .1
            .center();
        for pressed in [true, false] {
            draw(
                ctx,
                app,
                size,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
    }

    #[test]
    fn only_opt_in_and_back_or_escape_preserves_the_replay() {
        let ctx = Context::default();
        let mut app = Desktop::default();
        app.select_page(Page::Capture);
        click(&ctx, &mut app, "Large view");
        assert!(!app.large_view && !app.live.busy());
        app.preview_playback_at(12.).unwrap();
        click(&ctx, &mut app, "Large view");
        assert!(app.large_view);
        click(&ctx, &mut app, "Back");
        assert!(!app.large_view && app.live.replaying());
        app.select_page(Page::Overlay);
        click(&ctx, &mut app, "Large view");
        assert!(app.large_view);
        draw(
            &ctx,
            &mut app,
            vec2(940., 640.),
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(!app.large_view && app.live.replaying());
        assert_eq!(app.page, Page::Overlay);
        assert!(!app.live.hud && app.hotkeys.is_none() && !app.jobs.busy());
    }

    #[test]
    fn headlines_and_chart_keep_their_clocks_at_both_window_sizes() {
        let ctx = Context::default();
        let mut app = Desktop::default();
        app.preview_playback_at(12.).unwrap();
        app.large_view = true;
        for (timing, clock, size) in [
            (Timing::Present, "Present", vec2(940., 640.)),
            (Timing::Display, "Display", vec2(1920., 1080.)),
        ] {
            app.live.readout = Readout {
                fps: Some(1234.5),
                low1_fps: Some(82.3),
                low01_fps: None,
                stats_timing: timing,
                // Empty the other series to catch fallback to an unrelated clock.
                intervals_ms: if timing == Timing::Present {
                    vec![8.; 30]
                } else {
                    vec![]
                },
                display_intervals_ms: if timing == Timing::Display {
                    vec![6.; 30]
                } else {
                    vec![]
                },
                ..Default::default()
            };
            draw(&ctx, &mut app, size, vec![]);
            let texts = draw(&ctx, &mut app, size, vec![]);
            let window = Rect::from_min_size(Pos2::ZERO, size);
            for label in [
                "Offline replay",
                "Present FPS",
                "1234.5",
                "82.3",
                "—",
                &format!("{clock} 1% low"),
                &format!("{clock} 0.1% low"),
                &format!("{clock} intervals"),
            ] {
                assert!(
                    texts
                        .iter()
                        .any(|(s, r)| s == label && window.contains_rect(*r)),
                    "missing {label}: {texts:?}"
                );
            }
            assert!(!texts.iter().any(|(s, _)| s == "Waiting for frame events…"));
        }
        click(&ctx, &mut app, "Stop");
        assert!(!app.large_view && !app.live.busy());
    }

    #[test]
    fn modal_or_an_ended_session_never_leaves_a_hidden_prompt_or_stale_numbers() {
        let ctx = Context::default();
        let mut app = Desktop::default();
        app.preview_playback_at(12.).unwrap();
        app.large_view = true;
        app.confirm_close = true;
        app.handle_input(&ctx);
        assert!(app.confirm_close && !app.large_view);
        app.confirm_close = false;
        app.large_view = true;
        app.live.stop();
        app.handle_input(&ctx);
        assert!(!app.large_view);
    }
}
