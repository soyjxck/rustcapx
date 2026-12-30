//! A second-screen readout inside RustCap's existing window. No viewport creation,
//! movement or activation. Capture, replay and global shortcuts keep their normal clocks.

use super::{Desktop, Page, theme::*};
use crate::{model::Timing, overlay::Readout, plots};
use egui::{Align, CentralPanel, Context, Frame, Layout, Margin, Ui, vec2};

impl Desktop {
    pub(super) fn large_view_available(&self) -> bool {
        self.live.busy() || self.hotkeys.is_some()
    }

    pub(super) fn large_view_button(&mut self, ui: &mut Ui) {
        if !matches!(self.page, Page::Capture | Page::Overlay) {
            return;
        }
        if ui
            .add_enabled(!self.modal() && self.large_view_available(), secondary("Large view"))
            .on_hover_text("Fill this window with readings. Move it to a second display and press Esc to return.")
            .on_disabled_hover_text("Start monitoring, a recording or replay, or enable global shortcuts first.")
            .clicked()
        {
            self.large_view = true;
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn draw_large_view(&mut self, ctx: &Context) {
        backdrop(ctx);
        CentralPanel::default()
            .frame(Frame::new().inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                let busy = self.live.busy();
                let state = if !busy {
                    "Ready"
                } else if self.live.replaying() {
                    "Offline replay"
                } else if self.live.monitoring() {
                    "Monitoring"
                } else if !self.live.recording() {
                    "Preparing"
                } else {
                    "Recording"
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
                            self.prefs.source.name().to_owned()
                        } else if self.live.playback.as_ref().is_some_and(|p| p.ended()) {
                            "End of replay".to_owned()
                        } else {
                            self.live.status()
                        };
                        heading(ui, &status, 22.);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(secondary("Back"))
                                .on_hover_text("Esc · Return without stopping")
                                .clicked()
                            {
                                self.large_view = false;
                                ctx.request_repaint();
                            }
                            if busy && ui.add(tool(Glyph::Stop, "Stop", Tone::Stop)).clicked() {
                                self.live.stop();
                                self.large_view = false;
                                ctx.request_repaint();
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
                        heading(
                            ui,
                            &format!("{} to start", self.prefs.shortcuts.capture),
                            48.,
                        );
                        small(ui, "Waiting for the global capture shortcut");
                    });
                } else if !self.live.recording() {
                    ui.add_space(ui.available_height() * 0.3);
                    ui.vertical_centered(|ui| {
                        heading(ui, "Waiting for capture", 40.);
                    });
                } else {
                    readings(ui, &self.live.readout);
                }
            });
    }
}

fn readings(ui: &mut Ui, data: &Readout) {
    // The headline is always Present FPS. Keep the low averages and
    // their graph together on the clock selected by the capture pipeline.
    let (clock, intervals) = if data.stats_timing == Timing::Display {
        ("Display", &data.display_intervals_ms)
    } else {
        ("Present", &data.intervals_ms)
    };
    let metrics = [
        ("Present FPS".to_owned(), data.fps),
        (format!("{clock} 1% low"), data.low1_fps),
        (format!("{clock} 0.1% low"), data.low01_fps),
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
    panel(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            heading(ui, &format!("{clock} intervals"), 22.);
            small(ui, format!("Stutter  {}%", number(data.stutter_pct, 1)));
            if let Some(ms) = data.latency_ms {
                small(ui, format!("PC latency  {} ms", number(Some(ms), 1)));
            }
        });
        if intervals.is_empty() {
            small(ui, "Waiting for frame events…");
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
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportCommand};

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
