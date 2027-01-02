// Adapted from RustBurner. Copyright (c) 2026 Afterglow contributors.
// Distributed under the MIT license in rust/notices/RustBurner-MIT.txt.
//! A session-only second window mirrors the existing capture and replay clocks.
//! Only an explicit display choice opens it. Closing it never stops the session.
use super::{Appearance, Desktop, Page, language::Language, ui::*};
use crate::overlay::monitors::{Choice, Monitors, Stage};
use crate::{model::Timing, overlay::Readout, plots};
use gpui::{
    App, Bounds, Context, DisplayId, Div, FocusHandle, FontWeight, Pixels, Role, Window,
    WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas, div, point, prelude::*, size,
};
use std::{cell::Cell, rc::Rc};

const DISCONNECTED: &str = "Companion closed because the selected display disconnected.";
const PLACEMENT_FAILED: &str = "Could not place the companion. Use Large view in this window.";

pub(super) struct Companion {
    display: Choice,
    stage: Stage,
    // A pending asynchronous open holds only a weak reference. Closing or changing
    // the selection invalidates that request even if GPUI is still creating it.
    window: Rc<Cell<Option<WindowHandle<CompanionWindow>>>>,
}

fn selected_stage(monitors: &Monitors, choice: &Choice) -> Option<Stage> {
    // A unique match by model is useful for a saved HUD, but never redirect this
    // session's window to a different connector, including the game display.
    monitors
        .find(choice)
        .filter(|m| m.choice() == *choice)
        .map(|m| m.stage)
}

fn logical_bounds(stage: Stage, inset: f32) -> Bounds<Pixels> {
    let [x, y] = stage.corner;
    let [w, h] = stage.size.map(|v| v as f32);
    let dx = (w * inset).round();
    let dy = (h * inset).round();
    Bounds::new(
        point(x as f32 + dx, y as f32 + dy),
        size(w - 2. * dx, h - 2. * dy),
    )
    .map(|v| gpui::px(v / stage.scale))
}

fn near(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    [
        a.left() - b.left(),
        a.top() - b.top(),
        a.right() - b.right(),
        a.bottom() - b.bottom(),
    ]
    .into_iter()
    .all(|d| f32::from(d).abs() <= 2.)
}

fn options(stage: Stage, id: DisplayId) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(logical_bounds(stage, 0.06))),
        display_id: Some(id),
        titlebar: None,
        kind: WindowKind::Normal,
        focus: false,
        show: false,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    }
}

// Keep the companion hidden until the native window is on the requested screen.
// Windows may otherwise redirect a window to the primary display while unplugging.
fn show_checked(
    handle: WindowHandle<CompanionWindow>,
    stage: Stage,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<()> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos,
    };
    let raw = handle
        .update(cx, |view, window, _| {
            if !view.on_screen || !near(logical_bounds(stage, 0.06), window.bounds()) {
                return None;
            }
            let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(window).ok()?.as_raw()
            else {
                return None;
            };
            Some(raw.hwnd)
        })?
        .ok_or_else(|| anyhow::anyhow!(PLACEMENT_FAILED))?;
    // SAFETY: The live handle above belongs to our hidden GPUI window on the
    // current UI thread. No yield occurs. Show outside the window update because
    // the OS can synchronously dispatch visibility messages.
    let shown = unsafe {
        SetWindowPos(
            raw.get() as _,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
    anyhow::ensure!(shown != 0, "{}", std::io::Error::last_os_error());
    Ok(())
}

impl Desktop {
    pub(super) fn companion_open(&self) -> bool {
        self.designs.companion.is_some()
    }

    pub(super) fn close_companion(&mut self, cx: &mut Context<Self>) {
        self.designs.companion_menu = false;
        if let Some(companion) = self.designs.companion.take()
            && let Some(handle) = companion.window.take()
        {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    fn companion_notice(&mut self, text: &'static str, cx: &mut Context<Self>) {
        self.close_companion(cx);
        if !self.notice.as_ref().is_some_and(|notice| notice.error) {
            self.inform(self.prefs.language.text(text));
        }
        cx.notify();
    }

    fn open_companion(&mut self, display: Choice, cx: &mut Context<Self>) {
        self.close_companion(cx);
        let Some(stage) = selected_stage(&Monitors::watch(), &display) else {
            self.companion_notice(DISCONNECTED, cx);
            return;
        };
        let bounds = logical_bounds(stage, 0.);
        let Some(screen) = cx.displays().into_iter().find(|d| near(d.bounds(), bounds)) else {
            self.companion_notice(PLACEMENT_FAILED, cx);
            return;
        };
        let id = screen.id();
        let window = Rc::new(Cell::new(None));
        let pending = Rc::downgrade(&window);
        self.designs.companion = Some(Companion {
            display: display.clone(),
            stage,
            window,
        });
        let snapshot = Snapshot::new(self);
        cx.spawn(async move |desktop, cx| {
            if pending.strong_count() == 0 {
                return;
            }
            let result = cx
                .open_window(options(stage, id), move |window, cx| {
                    window.set_window_title("RustCapX Companion");
                    cx.new(|cx| CompanionWindow::new(snapshot, id, window, cx))
                })
                .await;
            if let Ok(handle) = result {
                if let Some(slot) = pending.upgrade()
                    && selected_stage(&Monitors::watch(), &display) == Some(stage)
                    && show_checked(handle, stage, cx).is_ok()
                {
                    slot.set(Some(handle));
                    return;
                }
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            if pending.strong_count() > 0 {
                let _ = desktop.update(cx, |app, cx| app.companion_notice(PLACEMENT_FAILED, cx));
            }
        })
        .detach();
    }

    pub(super) fn update_companion(&mut self, cx: &mut Context<Self>) {
        let Some(companion) = self.designs.companion.as_ref() else {
            return;
        };
        let Some(stage) = selected_stage(&Monitors::watch(), &companion.display) else {
            self.companion_notice(DISCONNECTED, cx);
            return;
        };
        if stage != companion.stage {
            // Resolution, DPI or desktop arrangement changed under the same display.
            self.open_companion(companion.display.clone(), cx);
            return;
        }
        let Some(handle) = companion.window.get() else {
            return;
        };
        let snapshot = Snapshot::new(self);
        match handle.update(cx, |view, _, cx| {
            if !view.on_screen {
                return false;
            }
            if view.snapshot != snapshot {
                view.snapshot = snapshot;
                cx.notify();
            }
            true
        }) {
            Ok(true) => (),
            Ok(false) => self.companion_notice(DISCONNECTED, cx),
            Err(_) => {
                // Escape, Close and the OS close button are final, even while minimized.
                self.designs.companion = None;
                cx.notify();
            }
        }
    }

    fn companion_menu(&self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let open = self.designs.companion_menu;
        let title = if self.companion_open() {
            "Companion on"
        } else {
            "Companion"
        };
        let picker = div().relative().flex_none().child(
            button(
                "companion",
                lang.text(title),
                self.companion_open(),
                !self.modal(),
                cx,
                move |app| app.designs.companion_menu = !open,
            )
            .aria_expanded(open)
            .tooltip(tip(lang.text(
                "Show readings in a separate window for exclusive fullscreen games.",
            )))
            .aria_description(
                lang.text("Show readings in a separate window for exclusive fullscreen games."),
            ),
        );
        if !open {
            return picker;
        }
        let mut menu = card(p)
            .id("companion-displays")
            .w(px(360.))
            .max_h(px(400.))
            .overflow_y_scroll()
            .occlude()
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                app.designs.companion_menu = false;
                cx.notify();
            }))
            .child(heading(lang.text("Second display"), p));
        if self.companion_open() {
            menu = menu.child(button_with_context(
                "close-companion",
                lang.text("Close companion"),
                false,
                true,
                cx,
                Self::close_companion,
            ));
        }
        let monitors = Monitors::watch();
        let lines = monitors.lines();
        if lines.len() < 2 {
            menu = menu.child(label(
                lang.text("Connect a second display or use Large view in this window."),
                13.,
                p.muted,
            ));
        } else {
            menu = menu.child(label(
                lang.text("Choose a display away from the fullscreen game."),
                13.,
                p.muted,
            ));
            for (i, (line, monitor)) in lines.into_iter().enumerate() {
                let display = monitor.choice();
                let selected = self
                    .designs
                    .companion
                    .as_ref()
                    .is_some_and(|c| c.display == display);
                menu = menu.child(
                    button_with_context(
                        ("companion-screen", i),
                        line,
                        selected,
                        true,
                        cx,
                        move |app, cx| app.open_companion(display.clone(), cx),
                    )
                    .justify_start()
                    .truncate(),
                );
            }
            menu = menu.child(label(lang.text("Shows monitoring, recordings and replay. Start a session separately in RustCapX."),13.,p.muted));
        }
        picker.child(gpui::deferred(
            gpui::anchored()
                .offset(point(px(0.), px(38.)))
                .snap_to_window_with_margin(px(8.))
                .child(menu),
        ))
    }

    pub(super) fn large_view_available(&self) -> bool {
        self.live.busy() || self.hotkeys.is_some()
    }

    fn enter_large_view(&mut self) {
        if !self.modal() && self.large_view_available() {
            self.designs.companion_menu = false;
            self.large_view = true;
        }
    }

    pub(super) fn large_view_button(&mut self, cx: &mut Context<Self>) -> Div {
        if !matches!(self.page, Page::Capture | Page::Overlay) {
            self.designs.companion_menu = false;
            return div().hidden();
        }
        if self.modal() {
            self.designs.companion_menu = false;
        }
        let lang = self.prefs.language;
        let enabled = !self.modal() && self.large_view_available();
        let hint = if enabled {
            "Fill this window with readings. Move it to a second display and press Esc to return."
        } else {
            "Start monitoring, a recording or replay, or enable global shortcuts first."
        };
        row()
            .child(
                button(
                    "large-view",
                    lang.text("Large view"),
                    false,
                    enabled,
                    cx,
                    Self::enter_large_view,
                )
                .debug_selector(|| "large-view".into())
                .aria_description(lang.text(hint))
                .tooltip(tip(lang.text(hint))),
            )
            .child(self.companion_menu(cx))
    }

    fn leave_large_view(&mut self, stop: bool) {
        if stop {
            self.live.stop();
        }
        self.large_view = false;
    }

    pub(super) fn draw_large_view(&mut self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let mut actions = row().flex_none();
        if self.live.busy() {
            actions = actions.child(
                button("large-stop", lang.text("Stop"), false, true, cx, |app| {
                    app.leave_large_view(true)
                })
                .debug_selector(|| "large-stop".into())
                .text_color(colors(cx).red),
            );
        }
        actions = actions.child(
            button("large-back", lang.text("Back"), false, true, cx, |app| {
                app.leave_large_view(false)
            })
            .debug_selector(|| "large-back".into())
            .aria_description(lang.text("Esc · Return without stopping")),
        );
        Snapshot::new(self).view(actions, false)
    }
}

struct CompanionWindow {
    snapshot: Snapshot,
    on_screen: bool,
    focus: FocusHandle,
}

impl CompanionWindow {
    fn new(
        snapshot: Snapshot,
        display: DisplayId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // Window::display enumerates physical screens. Recheck it on native
        // display changes instead of doing that work on each capture tick.
        let matches = move |window: &Window, cx: &App| {
            window
                .display(cx)
                .is_some_and(|screen| screen.id() == display)
        };
        cx.observe_window_display(window, move |view, window, cx| {
            view.on_screen = matches(window, cx);
            cx.notify();
        })
        .detach();
        Self {
            snapshot,
            on_screen: matches(window, cx),
            focus,
        }
    }
}

impl Render for CompanionWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::new(self.snapshot.appearance);
        begin_frame(p, cx);
        let close = self.snapshot.lang.text("Close");
        let root = div()
            .size_full()
            .bg(p.bg)
            .track_focus(&self.focus)
            .on_key_down(|ev, window, cx| {
                if ev.keystroke.key == "escape" {
                    window.remove_window();
                    cx.stop_propagation();
                }
            });
        if !self.on_screen {
            return root;
        }
        let actions = row().child(
            row()
                .id("companion-close")
                .role(Role::Button)
                .aria_label(close)
                .reachable(p)
                .cursor_pointer()
                .h(px(36.))
                .px(px(16.))
                .rounded(px(9.))
                .bg(p.tile)
                .hover(move |s| s.bg(p.hover))
                .child(label(close, 14., p.text))
                .on_click(|_, window, _| window.remove_window()),
        );
        root.child(self.snapshot.view(actions, true))
    }
}

#[derive(PartialEq)]
struct Snapshot {
    lang: Language,
    appearance: Appearance,
    state: &'static str,
    status: String,
    prompt: Option<(String, &'static str)>,
    readings: Option<Readout>,
}

impl Snapshot {
    fn new(app: &Desktop) -> Self {
        let lang = app.prefs.language;
        let live = &app.live;
        let state = if !live.busy() {
            "Ready"
        } else if live.replaying() {
            "Offline replay"
        } else if live.monitoring() {
            "Monitoring"
        } else if !live.recording() {
            "Preparing"
        } else {
            "Recording"
        };
        let status = if !live.busy() {
            lang.text(app.prefs.source.name()).to_owned()
        } else if live
            .playback
            .as_ref()
            .is_some_and(|playback| playback.ended())
        {
            lang.text("End of replay").to_owned()
        } else {
            live.status_in(lang)
        };
        let prompt = if !live.busy() {
            if app.hotkeys.is_some() {
                Some((
                    lang.message("{} to start", [app.prefs.shortcuts.capture.to_string()]),
                    lang.text("Waiting for the global capture shortcut"),
                ))
            } else {
                Some((
                    lang.text("Ready for a session").into(),
                    lang.text("Start monitoring, recording or replay in RustCapX."),
                ))
            }
        } else if !live.recording() {
            Some((lang.text("Waiting for capture").into(), ""))
        } else {
            None
        };
        Self {
            lang,
            appearance: app.prefs.appearance,
            state,
            status,
            prompt,
            readings: live.recording().then(|| live.readout.clone()),
        }
    }

    fn view(&self, actions: Div, companion: bool) -> Div {
        let p = Palette::new(self.appearance);
        let color = match self.state {
            "Ready" | "Offline replay" => p.muted,
            "Monitoring" => p.green,
            _ => p.red,
        };
        let mut page = col()
            .size_full()
            .p(px(18.))
            .bg(p.bg)
            .text_color(p.text)
            .child(
                row()
                    .w_full()
                    .flex_none()
                    .gap(px(14.))
                    .child(
                        label(self.lang.text(self.state), 14., color)
                            .font_weight(FontWeight::SEMIBOLD)
                            .bg(color.opacity(0.11))
                            .rounded_full()
                            .px(px(12.))
                            .py(px(6.))
                            .flex_none(),
                    )
                    .child(
                        label(self.status.clone(), 21., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .min_w(px(0.))
                            .flex_1()
                            .truncate(),
                    )
                    .child(actions),
            );
        if let Some((title, detail)) = &self.prompt {
            return page.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(label(title, 38., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(label(*detail, 16., p.muted)),
            );
        }
        if let Some(data) = &self.readings {
            let lang = self.lang;
            let readings = DashboardReadings::new(data, lang);
            page = page.child(
                canvas(
                    move |bounds, window, cx| {
                        let mut content =
                            readings.view(bounds, companion, lang, p).into_any_element();
                        content.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
                        content
                    },
                    |_, mut content, window, cx| content.paint(window, cx),
                )
                .w_full()
                .min_h(px(0.))
                .flex_1(),
            );
        }
        page
    }
}

// Present FPS always uses the present clock. Low averages and the graph use
// the same timing source selected by the capture pipeline.
struct DashboardReadings {
    rates: [(String, String); 3],
    sensors: Option<[(&'static str, String, &'static str); 4]>,
    graph_title: String,
    stutter: String,
    latency: Option<String>,
    samples: Vec<(f64, f64)>,
}

fn reading(value: Option<f64>, digits: usize) -> String {
    value
        .filter(|n| n.is_finite())
        .map_or_else(|| "—".into(), |n| format!("{n:.digits$}"))
}

impl DashboardReadings {
    fn new(data: &Readout, lang: Language) -> Self {
        let (clock, intervals) = if data.stats_timing == Timing::Display {
            (lang.text("Display"), &data.display_intervals_ms)
        } else {
            (lang.text("Present"), &data.intervals_ms)
        };
        let rates = [
            (lang.text("Present FPS").to_owned(), reading(data.fps, 1)),
            (
                lang.message("{} 1% low", [clock.to_owned()]),
                reading(data.low1_fps, 1),
            ),
            (
                lang.message("{} 0.1% low", [clock.to_owned()]),
                reading(data.low01_fps, 1),
            ),
        ];
        let sensors = [data.gpu_pct, data.gpu_c, data.gpu_w, data.cpu_pct]
            .iter()
            .any(Option::is_some)
            .then(|| {
                [
                    (lang.text("GPU load"), reading(data.gpu_pct, 0), "%"),
                    (lang.text("GPU temperature"), reading(data.gpu_c, 0), "°C"),
                    (lang.text("GPU power"), reading(data.gpu_w, 1), "W"),
                    (lang.text("CPU load"), reading(data.cpu_pct, 0), "%"),
                ]
            });
        let mut elapsed = 0.;
        let samples = intervals
            .iter()
            .map(|&ms| {
                elapsed += ms / 1000.;
                (elapsed, ms)
            })
            .collect();
        Self {
            rates,
            sensors,
            samples,
            graph_title: lang.message("{} intervals", [clock.to_owned()]),
            stutter: lang.message("Stutter  {}%", [reading(data.stutter_pct, 1)]),
            latency: data
                .latency_ms
                .map(|ms| lang.message("PC latency  {} ms", [reading(Some(ms), 1)])),
        }
    }

    fn view(self, bounds: Bounds<Pixels>, companion: bool, lang: Language, p: Palette) -> Div {
        let width = f32::from(bounds.size.width);
        let height = f32::from(bounds.size.height);
        let rate_height = (height * 0.34).clamp(96., 225.);
        let column_width = ((width - 24.) / 3. - 32.).max(1.);
        let mut rates = row().w_full().flex_none();
        for (title, rate) in self.rates {
            let characters = rate.chars().count().max(5) as f32;
            let font = (rate_height * 0.53)
                .min(column_width * 1.36 / characters)
                .clamp(18., 128.);
            let title_size = (column_width / 11.5).clamp(13., 26.);
            rates = rates.child(
                card(p)
                    .flex_1()
                    .min_w(px(0.))
                    .h(gpui::px(rate_height))
                    .gap(px(0.))
                    .justify_center()
                    .child(label(title, title_size, p.muted).truncate())
                    .child(
                        label(rate, font, p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_height(gpui::px(font * 1.1))
                            .whitespace_nowrap(),
                    ),
            );
        }
        let mut pane = col().size_full().child(rates);
        let mut room = height - rate_height - 12.;
        if companion
            && room >= 300.
            && width >= 620.
            && let Some(sensors) = self.sensors
        {
            let mut line = row().w_full().flex_none();
            for (name, value, unit) in sensors {
                line = line.child(
                    card(p)
                        .flex_1()
                        .gap(px(0.))
                        .p(px(12.))
                        .min_w(px(0.))
                        .h(px(80.))
                        .justify_center()
                        .child(label(name, 14., p.muted).truncate())
                        .child(
                            label(format!("{value} {unit}"), 24., p.text)
                                .font_weight(FontWeight::SEMIBOLD),
                        ),
                );
            }
            pane = pane.child(line);
            room -= 92.;
        }
        let mut header = row()
            .w_full()
            .gap(px(16.))
            .child(heading(self.graph_title, p).truncate().flex_1())
            .child(label(self.stutter, 14., p.muted));
        if let Some(latency) = self.latency {
            header = header.child(label(latency, 14., p.muted));
        }
        let graph = card(p)
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .child(header);
        pane.child(if self.samples.is_empty() {
            graph.child(label(lang.text("Waiting for frame events…"), 14., p.muted))
        } else {
            graph.child(plots::timeline(
                self.samples,
                "ms",
                p.blue,
                (room - 68.).max(60.),
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::monitors::simulated::{connect, monitor};

    fn test_app() -> gpui::TestAppContext {
        let builder = gpui::TestAppContext::builder().with_seed(0);
        #[cfg(windows)]
        let builder = builder.with_text_system(
            gpui_platform_windows::text_system().expect("DirectWrite initialization"),
        );
        let test = builder.build();
        test.update(|cx| begin_frame(Palette::new(Appearance::Dark), cx));
        test
    }

    #[test]
    fn opening_the_display_list_is_offline_and_does_not_open_a_window() {
        connect(&[
            monitor("Main", [0, 0], [1920, 1080], 1.),
            monitor("Studio", [-2560, 0], [2560, 1440], 1.5),
        ]);
        let mut test = test_app();
        let desktop = test.new(|_| Desktop::default());
        desktop.update(&mut test, |app, cx| {
            app.select_page(Page::Capture);
            app.designs.companion_menu = true;
            let _ = app.large_view_button(cx);
            assert!(
                Monitors::known()
                    .lines()
                    .iter()
                    .any(|(s, _)| s == "Studio  ·  2560 × 1440  ·  left")
            );
            assert!(!app.companion_open() && !app.live.busy() && !app.live.hud);
        });
        test.quit();
        test.run_until_parked();
    }

    #[test]
    fn placement_is_unfocused_hidden_windowed_and_scaled_on_negative_origins() {
        let stage = monitor("Left", [-2560, -300], [2560, 1440], 1.5).stage;
        let id = DisplayId::new(8);
        let opts = options(stage, id);
        assert_eq!(opts.display_id, Some(id));
        assert_eq!(opts.kind, WindowKind::Normal);
        assert!(!opts.focus && !opts.show && opts.titlebar.is_none());
        assert!(!opts.is_resizable && !opts.is_movable);
        let Some(WindowBounds::Windowed(bounds)) = opts.window_bounds else {
            panic!("expected windowed bounds")
        };
        assert_eq!(bounds.origin, point(px(-2406. / 1.5), px(-214. / 1.5)));
        assert_eq!(bounds.size, size(px(2252. / 1.5), px(1268. / 1.5)));
    }

    #[test]
    fn companion_tracks_replay_while_minimized_and_closes_independently() {
        let main = monitor("Main", [0, 0], [1920, 1080], 1.);
        let other = monitor("Left", [-2560, -300], [2560, 1440], 1.5);
        connect(&[main, other.clone()]);
        let mut test = test_app();
        let desktop = test.new(|_| Desktop::default());
        let snapshot = desktop.read_with(&test, |app, _| Snapshot::new(app));
        assert!(snapshot.readings.is_none());
        assert_eq!(snapshot.prompt.as_ref().unwrap().0, "Ready for a session");
        let handle = test.add_window(move |window, cx| {
            let id = window.display(cx).unwrap().id();
            CompanionWindow::new(snapshot, id, window, cx)
        });
        desktop.update(&mut test, |app, cx| {
            app.live.minimized = true;
            app.designs.companion = Some(Companion {
                display: other.choice(),
                stage: other.stage,
                window: Rc::new(Cell::new(Some(handle))),
            });
            app.preview_dashboard(super::super::Dashboard::Pacing)
                .unwrap();
            app.update_companion(cx);
            assert!(app.companion_open());
            assert!(!app.live.busy() && !app.live.hud && !app.jobs.busy());
            app.preview_playback_at(12.).unwrap();
            app.live.readout.gpu_c = Some(67.);
        });
        for fps in [121.4, 42.7] {
            desktop.update(&mut test, |app, cx| {
                app.live.readout.fps = Some(fps);
                app.update_companion(cx);
                assert!(!app.live.sensors && app.companion_open());
            });
            test.run_until_parked_with_frame();
            handle
                .read_with(&test, |view, _| {
                    assert_eq!(view.snapshot.state, "Offline replay");
                    let values = view.snapshot.readings.as_ref().unwrap();
                    assert_eq!(values.fps, Some(fps));
                    let readings = DashboardReadings::new(values, Language::English);
                    assert_eq!(
                        readings.sensors.unwrap()[1],
                        ("GPU temperature", "67".into(), "°C")
                    );
                })
                .unwrap();
        }
        test.simulate_keystrokes(handle.into(), "escape");
        test.run_until_parked_with_frame();
        desktop.update(&mut test, |app, cx| {
            app.update_companion(cx);
            assert!(!app.companion_open() && app.live.replaying() && !app.live.hud);
        });
        test.quit();
        test.run_until_parked();
    }

    #[test]
    fn companion_never_uses_the_primary_as_a_disconnect_fallback() {
        connect(&[monitor("Main", [0, 0], [1920, 1080], 1.)]);
        let other = monitor("Above", [0, -1080], [1920, 1080], 1.);
        let mut test = test_app();
        let desktop = test.new(|_| Desktop::default());
        desktop.update(&mut test, |app, cx| {
            app.designs.companion = Some(Companion {
                display: other.choice(),
                stage: other.stage,
                window: Rc::new(Cell::new(None)),
            });
            app.preview_playback_at(12.).unwrap();
            app.update_companion(cx);
            assert!(!app.companion_open() && app.live.replaying());
            assert!(app.notice.as_ref().unwrap().text.contains("disconnected"));
        });
        test.quit();
        test.run_until_parked();
    }

    #[test]
    fn large_view_requires_opt_in_and_back_preserves_the_replay() {
        let mut app = Desktop::default();
        app.select_page(Page::Capture);
        app.enter_large_view();
        assert!(!app.large_view && !app.live.busy());
        app.preview_playback_at(12.).unwrap();
        app.enter_large_view();
        assert!(app.large_view);
        app.leave_large_view(false);
        assert!(!app.large_view && app.live.replaying());
        app.select_page(Page::Overlay);
        app.enter_large_view();
        assert!(app.large_view);
        app.leave_large_view(false);
        assert_eq!(app.page, Page::Overlay);
        assert!(!app.live.hud && app.hotkeys.is_none() && !app.jobs.busy());
        app.enter_large_view();
        app.leave_large_view(true);
        assert!(!app.live.busy() && !app.large_view);
    }

    #[test]
    #[cfg(all(windows, debug_assertions))]
    fn large_view_native_controls_and_escape_preserve_the_current_page() {
        let mut test = test_app();
        let (desktop, mut window) = test.add_window_view(|_, _| {
            let mut app = Desktop::default();
            app.preview_playback_at(12.).unwrap();
            app.select_page(Page::Overlay);
            app
        });
        window.simulate_resize(size(px(1280.), px(880.)));
        let mut click = |selector| {
            test.run_until_parked_with_frame();
            let at = window.debug_bounds(selector).unwrap().center();
            window.simulate_mouse_move(at, None, Default::default());
            window.simulate_click(at, Default::default());
            test.run_until_parked_with_frame();
        };
        click("large-view");
        assert!(desktop.read_with(&test, |app, _| app.large_view));
        click("large-back");
        desktop.read_with(&test, |app, _| {
            assert!(!app.large_view && app.live.replaying())
        });
        click("large-view");
        window.simulate_keystrokes("escape");
        test.run_until_parked_with_frame();
        desktop.read_with(&test, |app, _| {
            assert_eq!(app.page, Page::Overlay);
            assert!(!app.large_view && app.live.replaying() && !app.live.hud);
        });
        test.quit();
        test.run_until_parked();
    }

    #[test]
    fn headlines_and_chart_keep_their_clocks_at_both_window_sizes() {
        for (timing, clock, dimensions) in [
            (Timing::Present, "Present", (940., 640.)),
            (Timing::Display, "Display", (1920., 1080.)),
        ] {
            let data = Readout {
                fps: Some(1234.5),
                low1_fps: Some(82.3),
                low01_fps: None,
                stats_timing: timing,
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
            let readings = DashboardReadings::new(&data, Language::English);
            assert_eq!(readings.rates[0], ("Present FPS".into(), "1234.5".into()));
            assert_eq!(
                readings.rates[1],
                (format!("{clock} 1% low"), "82.3".into())
            );
            assert_eq!(readings.rates[2], (format!("{clock} 0.1% low"), "—".into()));
            assert_eq!(readings.graph_title, format!("{clock} intervals"));
            assert_eq!(readings.samples.len(), 30);
            let mut test = test_app();
            let mut snapshot = Snapshot::new(&Desktop::default());
            snapshot.prompt = None;
            snapshot.readings = Some(data);
            test.open_window(
                size(px(dimensions.0), px(dimensions.1)),
                move |window, cx| {
                    let id = window.display(cx).unwrap().id();
                    CompanionWindow::new(snapshot, id, window, cx)
                },
            );
            test.run_until_parked_with_frame();
            test.quit();
            test.run_until_parked();
        }
    }

    #[test]
    fn modal_or_an_ended_session_never_leaves_a_hidden_prompt_or_stale_numbers() {
        let mut app = Desktop::default();
        app.preview_playback_at(12.).unwrap();
        app.enter_large_view();
        app.confirm_close = true;
        app.tick(false);
        assert!(app.confirm_close && !app.large_view);
        app.confirm_close = false;
        app.enter_large_view();
        app.live.stop();
        app.tick(false);
        assert!(!app.large_view && Snapshot::new(&app).readings.is_none());
    }
}
