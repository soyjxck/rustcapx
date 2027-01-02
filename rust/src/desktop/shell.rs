//! Window chrome shared by the interactive desktop and offscreen previews.
use super::{Appearance, Desktop, Page, scrollbar::Scrollbar, settings::rate_text, ui::*};
use gpui::{
    App, ClipboardItem, ClipboardKind, Context, Div, ExternalPaths, FocusHandle, FontWeight, Hsla,
    ImageFrame, InputEvent, KeyDownEvent, Pixels, RenderImage, ScrollDelta, ScrollEvent,
    ScrollHandle, Stateful, WeakFocusHandle, Window, WindowAppearance, div, img, point, prelude::*,
};
use std::{
    borrow::Cow,
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) mod focus;

// Symbols of Segoe MDL2 Assets, the icon font of Windows.
const OPEN: &str = "\u{ed25}";
const SAVE: &str = "\u{e74e}";
const EXPORT: &str = "\u{ede1}";
const RECORD: &str = "\u{eccb}";
const STOP: &str = "\u{e71a}";

#[derive(Default)]
pub(super) struct Shell {
    focus: Option<FocusHandle>,
    /// What had the focus when the last frame was drawn.
    focused: Option<WeakFocusHandle>,
    /// The control on the page that had it last. Tab goes on from there.
    last: Option<WeakFocusHandle>,
    page: Option<Page>,
    mode: Option<Appearance>,
    pub(super) scroll: ScrollHandle,
    bar: Scrollbar,
    nav: ScrollHandle,
    /// Whether a dialog was open and whether another window had the keyboard.
    covered: (bool, bool),
    /// The notice whose text is on the clipboard.
    copied: Option<Instant>,
    pub(super) confirm_defaults: bool,
}
struct Brand {
    logo: Option<Arc<RenderImage>>,
    font: &'static str,
    dusk: Option<Arc<RenderImage>>,
    daylight: Option<Arc<RenderImage>>,
}
impl gpui::Global for Brand {}

pub(super) fn install(cx: &mut App) {
    let fonts = cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../../fonts/HostGrotesk-Text.ttf")),
        Cow::Borrowed(include_bytes!("../../fonts/HostGrotesk-Semibold.ttf")),
    ]);
    let logo = image::RgbaImage::from_raw(64, 64, crate::icon::rgba(64))
        .and_then(|image| ImageFrame::from_rgba(image, Duration::ZERO).ok())
        .map(|frame| Arc::new(RenderImage::from_frames([frame])));
    cx.set_global(Brand {
        logo,
        dusk: glass::ambient(true),
        daylight: glass::ambient(false),
        font: if fonts.is_ok() {
            "Host Grotesk"
        } else {
            "Segoe UI"
        },
    });
}

/// File actions collapse to icons in narrow windows. Keep the record symbol
/// beside the caption of the primary action.
struct Tool {
    id: &'static str,
    icon: &'static str,
    name: &'static str,
    /// What the tooltip adds to the name, such as the shortcut.
    hint: &'static str,
    caption: bool,
}

impl Tool {
    fn button(
        self,
        primary: bool,
        enabled: bool,
        cx: &mut Context<Desktop>,
        action: impl Fn(&mut Desktop, &mut Context<Desktop>) + 'static,
    ) -> Stateful<Div> {
        let p = colors(cx);
        let (name, caption) = (self.name, self.caption);
        let tip = match (caption, self.hint) {
            (true, text) => text.to_owned(),
            (false, "") => name.to_owned(),
            (false, text) => format!("{name}  ·  {text}"),
        };
        let face = if caption && !primary {
            div().child(name)
        } else {
            let ink = if !primary {
                p.text
            } else if p.dark {
                p.on_selected
            } else {
                gpui::rgb(0xff7796).into()
            };
            icon(self.icon, 16., ink)
        };
        let text = if caption && primary { name } else { "" };
        glass::tool(
            button_with_context(self.id, text, primary, enabled, cx, action),
            p,
            primary,
        )
        .debug_selector(|| name.to_owned())
        .aria_label(name)
        .h(px(34.))
        .flex_row_reverse()
        .when(!caption || !primary, |tool| tool.gap(px(0.)))
        .when(!caption, |tool| tool.size(px(34.)).px(px(0.)))
        .child(face.debug_selector(|| format!("toolbar-{}", self.id)))
        .when(!tip.is_empty(), |tool| tool.help(tip))
    }
}

/// The number on the key of a page shortcut. The digit row of a French keyboard types "é" where
/// others have the 2, and GPUI reports that character. Windows knows which key types it.
fn digit_key(key: &str) -> Option<usize> {
    if let Ok(digit) = key.parse() {
        return Some(digit);
    }
    let mut characters = key.encode_utf16();
    let (Some(typed), None) = (characters.next(), characters.next()) else {
        return None;
    };
    // SAFETY: passes a value and only reads the keyboard layout of this thread.
    let found = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::VkKeyScanW(typed) };
    if found != -1 {
        let [code, shift] = found.to_le_bytes();
        return (shift == 0 && code.is_ascii_digit()).then(|| usize::from(code - b'0'));
    }
    // It comes from another layout. Of the app's languages only French has such a digit row.
    "&é\"'(-è_ç"
        .encode_utf16()
        .position(|unit| unit == typed)
        .map(|index| index + 1)
}

impl Shell {
    /// How far a key moves the page. Controls get the key first, so a slider keeps its arrows.
    fn step(&self, key: &str) -> Option<Pixels> {
        let screen = self.scroll.bounds().size.height - px(40.);
        Some(match key {
            "up" => px(-57.),
            "down" => px(57.),
            "pageup" => -screen,
            "pagedown" => screen,
            "home" => -self.scroll.max_offset().y,
            "end" => self.scroll.max_offset().y,
            _ => return None,
        })
    }

    fn scroll_by(&self, step: Pixels) {
        let at = self.scroll.offset();
        let y = (at.y - step).clamp(-self.scroll.max_offset().y, px(0.));
        self.scroll.set_offset(point(at.x, y));
    }
}

impl Page {
    fn glyph(self) -> &'static str {
        match self {
            Self::Library => "\u{e8b7}",
            Self::Capture => "\u{e7c8}",
            Self::Analysis => "\u{e9d2}",
            Self::Compare => "\u{e8fd}",
            Self::Sensors => "\u{e9d9}",
            Self::Overlay => "\u{e7f4}",
            Self::Pacer => "\u{e916}",
            Self::Exchange => "\u{e72d}",
            Self::Settings => "\u{e713}",
        }
    }
}

impl Desktop {
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        if self.updates.installing() {
            return;
        }
        if mods.control && !mods.alt && self.zoom_key(key, window) {
            // Works in dialogs, in the large view and while the key is held, too.
        } else if key == "tab" {
            // Escape in a field or a click beside the controls leaves the focus with the window.
            let root = self.shell.focus.as_ref();
            if root.is_some_and(|root| root.is_focused(window))
                && let Some(last) = self.shell.last.as_ref().and_then(|last| last.upgrade())
                && last.is_rendered(window)
            {
                window.focus(&last, cx);
            }
            if mods.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
        } else if key == "escape" {
            if self.file_dialog.cancel(cx.background_executor().now()) {
                // Only another program's dialog leaves the keys to this window.
            } else if self.confirm_close {
                self.cancel_close();
            } else if self.modal() {
                self.dismiss_library_dialog();
            } else if self.large_view {
                self.large_view = false;
            } else {
                return;
            }
        } else if !mods.modified()
            && !self.modal()
            && !self.large_view
            && let Some(step) = self.shell.step(key)
        {
            self.shell.scroll_by(step);
        } else if self.modal() || self.large_view || mods.shift || event.is_held {
            return;
        } else if mods.alt && !mods.control {
            let Some(page) = digit_key(key)
                .and_then(|n| n.checked_sub(1))
                .and_then(|i| Page::ALL.get(i))
            else {
                return;
            };
            self.navigate(*page);
        } else if mods.control && !mods.alt {
            match key {
                "o" => self.open_dialog(cx),
                "s" if self.can_save() && !self.jobs.writing() => self.save(self.current.record),
                "e" => self.start_export(),
                _ => return,
            }
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn can_save(&self) -> bool {
        matches!(
            self.page,
            Page::Analysis | Page::Library | Page::Sensors | Page::Compare
        )
    }
    /// Red stands for a recording. A replay only reads one.
    fn session_color(&self, p: Palette) -> Hsla {
        if self.live.replaying() {
            p.muted
        } else if self.live.monitoring() {
            p.green
        } else {
            p.red
        }
    }
    fn sidebar(&self, compact: bool, short: bool, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let mut brand = row()
            .h(px(if short { 44. } else { 56. }))
            .flex_none()
            .gap(px(10.))
            .px(px(12.));
        if let Some(logo) = cx.try_global::<Brand>().and_then(|b| b.logo.clone()) {
            brand = brand.child(img(logo).size(px(30.)).flex_none());
        }
        brand = brand.child(
            label("RustCapX", if compact { 17. } else { 21. }, p.text)
                .font_weight(FontWeight::BOLD),
        );
        let mut nav = col().gap(px(0.)).flex_none();
        for i in [0, 1, 2, 3, 4, 5, 7, 8, 6] {
            let page = Page::ALL[i];
            let title = lang.text(page.label());
            let active = self.page == page;
            let link = tab(("nav", i), "", active, true, cx, move |app| {
                app.navigate(page)
            });
            let mut link = glass::navigation(link, p, active)
                .debug_selector(|| format!("nav-{}", page.label()))
                .aria_label(title)
                .help(format!("{title}    Alt + {}", i + 1))
                .w_full()
                .justify_start()
                .text_color(p.text)
                .px(px(if compact { 6. } else { 22. }))
                .gap(px(0.))
                .rounded(px(15.))
                .h(px(if short { 36. } else { 44. }))
                .child(
                    icon(page.glyph(), 17., if active { p.rose } else { p.text })
                        .mr(px(if compact { 9. } else { 13. })),
                )
                .child(label(title, if compact { 14. } else { 16. }, p.text).truncate());
            if page == Page::Capture && self.live.busy() {
                link = link.child(
                    div()
                        .debug_selector(|| "session-light".into())
                        .ml_auto()
                        .rounded_full()
                        .size(px(7.))
                        .bg(self.session_color(p)),
                );
            } else if page == Page::Compare && !self.pins.is_empty() {
                link = link.child(label(self.pins.len().to_string(), 12., p.text).ml_auto());
            }
            nav = nav.child(link);
        }
        let (caption, value) = if self.live.busy() {
            (
                if self.live.replaying() {
                    lang.text("Replay")
                } else {
                    lang.text("Live FPS")
                },
                self.live
                    .readout
                    .fps
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "—".into()),
            )
        } else {
            (lang.text("Ref. FPS"), rate_text(self.prefs.target))
        };
        let hint = if self.live.replaying() {
            "Frames per second in the replay"
        } else if self.live.busy() {
            "Frames per second in the current monitoring or capture session"
        } else {
            "Frame budget for analysis and pacing simulations. No limit is applied."
        };
        let footer = col()
            .mt_auto()
            .flex_none()
            .px(px(if compact { 10. } else { 18. }))
            .pb(px(6.))
            .gap(px(2.))
            .child(label(caption, 13., p.muted))
            .child(
                label(value, if compact { 22. } else { 27. }, p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .help(lang.text(hint));
        focus::area(&self.shell.nav, cx);
        glass::sidebar(col(), p)
            .rounded(px(18.))
            .p(px(10.))
            .flex_none()
            .self_stretch()
            .mb(px(if short { 0. } else { 22. }))
            .w(px(if compact { 156. } else { 209. }))
            .gap(px(8.))
            .child(brand)
            .child(
                div()
                    .id("nav-scroll")
                    .min_h_0()
                    .flex_1()
                    .track_scroll(&self.shell.nav)
                    .overflow_y_scroll()
                    .child(nav),
            )
            .child(footer)
    }

    fn toolbar(&mut self, width: f32, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let title = if self.page == Page::Capture && self.live.busy() {
            if self.live.replaying() {
                "Offline replay"
            } else if self.live.monitoring() {
                "Monitoring"
            } else {
                "Recording"
            }
        } else {
            self.page.title()
        };
        // The file tools shrink to their icons before the title and the activity run out of room.
        let wide = width >= 1170.;
        let mut activity = row().flex_1().min_w(px(0.)).gap(px(6.)).pl(px(5.));
        let job = self.jobs.status().map(|text| lang.text(text).to_owned());
        if job.is_some() || self.live.busy() {
            let light = if job.is_some() {
                p.muted
            } else {
                self.session_color(p)
            };
            let text = job.unwrap_or_else(|| self.live.status_in(lang));
            activity = activity
                .child(div().size(px(6.)).flex_none().rounded_full().bg(light))
                .child(
                    label(&text, 13., p.muted)
                        .id("activity")
                        .debug_selector(|| "activity".into())
                        .min_w(px(0.))
                        .truncate()
                        .help(text),
                );
        }
        let open = Tool {
            id: "open-record",
            icon: OPEN,
            name: lang.text("Open record…"),
            hint: lang.text("Ctrl + O, or drop CSV and JSON files anywhere in the window"),
            caption: wide,
        };
        let mut bar = row()
            .w_full()
            .flex_none()
            .min_h(px(44.))
            .flex_wrap()
            .gap(px(9.))
            .child(
                label(lang.text(title), 28., p.text)
                    .debug_selector(|| "page-title".into())
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(activity)
            .child(open.button(false, true, cx, Self::open_dialog));
        if self.can_save() {
            let save = Tool {
                id: "save-record",
                icon: SAVE,
                name: lang.text("Save copy"),
                hint: lang.text("Ctrl + S  ·  New file in your recordings folder"),
                // The notice about a new record tells the user to save a copy.
                caption: wide || self.selected().unsaved,
            };
            let export = Tool {
                id: "export-record",
                icon: EXPORT,
                name: lang.text("Export…"),
                hint: lang.text("Ctrl + E"),
                caption: wide,
            };
            bar = bar
                .child(save.button(false, !self.jobs.writing(), cx, |app, _| {
                    app.save(app.current.record)
                }))
                .child(export.button(false, true, cx, |app, _| app.start_export()));
        }
        bar = bar.child(self.large_view_button(cx));
        // Windows allows a smaller window only on a display that is small at its scale.
        let caption = width >= 860.;
        if self.live.busy() {
            let stop = if self.live.replaying() {
                "Stop replay"
            } else if self.live.switching() {
                "Cancel recording"
            } else if self.live.monitoring() {
                "Stop monitoring"
            } else {
                "Stop capture"
            };
            let stop = Tool {
                id: "stop-session",
                icon: STOP,
                name: lang.text(stop),
                hint: "",
                caption,
            };
            bar = bar.child(
                stop.button(false, true, cx, |app, _| app.live.stop())
                    .text_color(p.red),
            );
        } else if self.page != Page::Capture {
            let capture = Tool {
                id: "new-capture",
                icon: RECORD,
                name: lang.text("New capture"),
                hint: "Alt + 2",
                caption,
            };
            bar = bar.child(capture.button(true, true, cx, |app, _| app.navigate(Page::Capture)));
        }
        let (glyph, mode, switch) = if self.prefs.appearance == Appearance::Dark {
            ("\u{e706}", Appearance::Light, "Switch to light mode")
        } else {
            ("\u{e708}", Appearance::Dark, "Switch to dark mode")
        };
        let switch = lang.text(switch);
        bar.child(
            glass::tool(
                button("theme", glyph, false, true, cx, move |app| {
                    app.choose_appearance(mode)
                }),
                p,
                false,
            )
            .w(px(36.))
            .h(px(34.))
            .px(px(0.))
            .text_size(px(16.))
            .font_family("Segoe MDL2 Assets")
            .font_weight(FontWeight::NORMAL)
            .debug_selector(|| "theme-switch".into())
            .help(format!("{} · {switch}", mode.name()))
            .aria_label(switch),
        )
    }

    fn workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (width, height) = viewport(window);
        let compact = width < 1080.;
        let gap = if compact { 10. } else { 12. };
        let p = colors(cx);
        if self.shell.page != Some(self.page) {
            self.shell.page = Some(self.page);
            self.shell.confirm_defaults = false;
            self.shell.scroll.set_offset(Default::default());
        }
        let toolbar = self.toolbar(width, cx);
        let page = match self.page {
            Page::Capture => self.capture_page(cx),
            Page::Library => self.library_page(cx),
            Page::Analysis => self.analysis_page(cx),
            Page::Compare => self.compare_page(cx),
            Page::Sensors => self.sensors_page(cx),
            Page::Overlay => self.overlay_page(cx),
            Page::Pacer => self.pacer_page(cx),
            Page::Exchange => self.exchange_page(cx),
            Page::Settings => self.settings_page(cx),
        };
        let content = div()
            .id(("page", self.page as usize))
            .track_scroll(&self.shell.scroll)
            .min_h_0()
            .flex_1()
            .overflow_scroll()
            .child(page.w_full().flex_none().pb(px(10.)));
        row()
            .size_full()
            .items_start()
            .pr(px(gap))
            .gap(px(if compact { 10. } else { 19. }))
            .child(self.sidebar(compact, height < 695., cx))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pt(px(6.))
                    .gap(px(9.))
                    .child(toolbar)
                    .child(content),
            )
            .child(self.shell.bar.draw(&self.shell.scroll, gap, p.muted))
    }

    fn cancel_close(&mut self) {
        self.confirm_close = false;
        self.write_stalled(false, Instant::now());
    }
    fn exit_prompt(&mut self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let pending = self.jobs.writing() || self.screenshot.is_some() || self.media_busy();
        let stalled = self.write_stalled(!self.live.busy() && pending, Instant::now());
        let mut prompt = card(p).bg(p.panel).w(px(438.)).p(px(22.));
        if self.live.busy() {
            let description = lang.text("Stop to finish the session before closing. Monitoring sessions discard their frames.");
            prompt = prompt
                .child(heading(lang.text("A session is in progress"), p))
                .child(label(description, 14., p.muted))
                .child(button(
                    "finish",
                    lang.text("Stop and finish"),
                    true,
                    true,
                    cx,
                    |app| app.live.stop(),
                ));
        } else if pending {
            prompt = prompt
                .child(heading(lang.text("Finishing file operations"), p))
                .child(label(
                    lang.text("Keep this window open until pending files have been written."),
                    14.,
                    p.muted,
                ));
            if stalled {
                let warning = lang.text("Closing now can lose recordings, edits and exports. A file being sent may still arrive.");
                prompt = prompt
                    .child(label(warning, 14., p.red))
                    .child(toggle(
                        "accept-loss",
                        lang.text("I accept losing unsaved data"),
                        self.abandon_writes,
                        true,
                        cx,
                        |app, v| app.abandon_writes = v,
                    ))
                    .child(button(
                        "abandon",
                        lang.text("Close without finishing"),
                        false,
                        self.abandon_writes,
                        cx,
                        |app| app.allow_close = true,
                    ));
            }
        } else {
            let dirty: Vec<_> = self
                .records
                .iter()
                .filter(|r| r.unsaved)
                .map(|r| r.id)
                .collect();
            let work = !dirty.is_empty() || self.edit_dialog.is_some() || self.jobs.editing();
            let settings = self.profile.behind();
            if !work && !settings {
                prompt = prompt
                    .child(heading(lang.text("Ready to close"), p))
                    .child(button(
                        "exit",
                        lang.text("Close RustCapX"),
                        true,
                        true,
                        cx,
                        |app| app.allow_close = app.tick(true),
                    ));
            } else {
                prompt = prompt.child(heading(lang.text("Keep unsaved changes?"), p));
                if work {
                    let description = lang.text("Closing discards unsaved copies and pending edits. Your original records are unchanged.");
                    prompt = prompt.child(label(description, 14., p.muted));
                }
                if settings {
                    prompt = prompt
                        .child(label(
                            lang.text("Your last changes to the settings are not saved."),
                            14.,
                            p.muted,
                        ))
                        .child(button(
                            "save-settings",
                            lang.text("Save settings"),
                            !work,
                            true,
                            cx,
                            |app| app.keep_settings(true),
                        ));
                }
                if self.jobs.editing() {
                    prompt = prompt.child(label(
                        lang.text("An edit is still in progress. Wait to save its result."),
                        14.,
                        p.gold,
                    ));
                }
                if !dirty.is_empty() {
                    prompt = prompt.child(button(
                        "save-all",
                        lang.text("Save unsaved records"),
                        true,
                        true,
                        cx,
                        move |app| {
                            for &id in &dirty {
                                app.save(id);
                            }
                        },
                    ));
                }
                prompt = prompt.child(
                    button(
                        "discard",
                        lang.text("Discard changes and close"),
                        false,
                        true,
                        cx,
                        |app| app.allow_close = !app.install_on_exit(),
                    )
                    .text_color(p.red),
                );
            }
            if let Some(n) = self.notice.as_ref().filter(|n| n.error) {
                prompt = prompt.child(label(n.text.clone(), 14., p.red));
            }
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::black().opacity(0.54))
            .flex()
            .justify_center()
            .items_center()
            .child(Modal(
                div()
                    .id("exit-prompt")
                    .role(gpui::Role::Dialog)
                    .aria_label(lang.text("Close RustCapX"))
                    .max_h(gpui::relative(0.96))
                    .overflow_y_scroll()
                    .child(prompt.child(button(
                        "return",
                        lang.text("Return to workspace"),
                        false,
                        true,
                        cx,
                        Self::cancel_close,
                    ))),
            ))
    }
}

impl Desktop {
    fn follow_focus(&mut self, root: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        let focused = window.focused(cx).filter(|focused| focused != root);
        let at = focused.as_ref().map(FocusHandle::downgrade);
        if self.shell.focused == at {
            return;
        }
        if at.is_some() {
            if !self.modal() {
                self.shell.last.clone_from(&at);
            }
            if window.last_input_was_keyboard() {
                focus::begin(cx);
                cx.defer_in(window, |_, window, cx| {
                    if focus::reveal(window, cx) {
                        cx.notify();
                    }
                });
            }
        }
        self.shell.focused = at;
    }

    /// GPUI shows a tooltip as long as the pointer rests on its button, even once a dialog of
    /// RustCapX or Windows lies over the button. Scrolling dismisses tooltips, so pretend to.
    fn hide_covered_tooltip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let covered = (self.modal(), !window.is_window_active());
        let before = std::mem::replace(&mut self.shell.covered, covered);
        if ((covered.0 && !before.0) || (covered.1 && !before.1)) && window.is_window_hovered() {
            window.defer(cx, |window, cx| {
                let still = ScrollEvent {
                    position: window.mouse_position(),
                    delta: ScrollDelta::Pixels(Default::default()),
                    modifiers: window.modifiers(),
                    touch_phase: Default::default(),
                    source: Default::default(),
                };
                window.dispatch_event(still.to_platform_input(), cx);
            });
        }
    }
}

impl Desktop {
    /// The whole window. `render` calls it.
    pub(super) fn draw(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::new(self.prefs.appearance);
        begin_frame(p, cx);
        apply_zoom(self.prefs.zoom, window, cx);
        if self.shell.mode != Some(self.prefs.appearance) {
            self.shell.mode = Some(self.prefs.appearance);
            if self.shutdown_on_drop {
                cx.set_window_appearance(Some(match self.prefs.appearance {
                    Appearance::Light => WindowAppearance::Light,
                    Appearance::Dark => WindowAppearance::Dark,
                }));
            }
        }
        let focus = self
            .shell
            .focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if window.focused(cx).is_none() {
            window.focus(&focus, cx);
        }
        self.follow_focus(&focus, window, cx);
        self.hide_covered_tooltip(window, cx);
        let mut root = col()
            .id("rustcapx")
            .track_focus(&focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .gap(px(0.))
            .bg(p.bg)
            .text_color(p.text)
            .font_family(cx.try_global::<Brand>().map_or("Segoe UI", |b| b.font))
            .text_size(px(14.))
            .line_height(px(19.))
            .on_key_down(cx.listener(|app, event, window, cx| {
                super::crash::guard(|| app.key(event, window, cx));
            }));
        if let Some(modal) = self.update_modal(cx) {
            return root.child(modal);
        }
        if !self.modal() && !self.large_view {
            root = root
                .drag_over::<ExternalPaths>(move |style, _, _, _| {
                    style.border_2().border_color(p.blue)
                })
                .on_drop(cx.listener(|app, paths: &ExternalPaths, _, cx| {
                    if !app.modal() && !app.updates.installing() && !paths.paths().is_empty() {
                        super::crash::guard(|| app.enqueue_paths(paths.paths().to_vec()));
                        cx.notify();
                    }
                }));
        }
        if let Some(wash) = cx.try_global::<Brand>().and_then(|b| {
            if p.dark {
                b.dusk.clone()
            } else {
                b.daylight.clone()
            }
        }) {
            root = root.child(
                img(wash)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(gpui::ObjectFit::Fill),
            );
        }
        root = root.children(self.media_status(cx));
        let body = if self.large_view && !self.modal() {
            self.draw_large_view(cx)
        } else {
            self.workspace(window, cx)
        };
        root = root.child(div().flex_1().min_h_0().w_full().child(body));
        if let Some(n) = &self.notice {
            let lang = self.prefs.language;
            let (text, created) = (n.text.clone(), n.created);
            let copied = self.shell.copied == Some(created);
            root = root.child(
                row()
                    .absolute()
                    .bottom(px(22.))
                    .right(px(28.))
                    .max_w(px(610.))
                    .bg(p.tile)
                    .rounded(px(12.))
                    .shadow_lg()
                    .border_1()
                    .border_color(p.border)
                    .p(px(10.))
                    .occlude()
                    .child(
                        div()
                            .id("notice-text")
                            .flex_1()
                            .min_w_0()
                            .max_h(px(196.))
                            .overflow_y_scroll()
                            .child(label(
                                n.text.clone(),
                                14.,
                                if n.error { p.red } else { p.text },
                            ))
                            .announced(n.error),
                    )
                    .child(button_with_context(
                        "copy-notice",
                        lang.text(if copied { "Copied" } else { "Copy" }),
                        false,
                        true,
                        cx,
                        move |app, cx| {
                            cx.write_clipboard(
                                ClipboardKind::Standard,
                                ClipboardItem::new_string(text.clone()),
                            );
                            app.shell.copied = Some(created);
                        },
                    ))
                    .child(button(
                        "dismiss",
                        lang.text("Dismiss"),
                        false,
                        true,
                        cx,
                        |app| app.notice = None,
                    )),
            );
        }
        if self.confirm_close {
            root = root.child(self.exit_prompt(cx));
        } else {
            root = root.children(self.library_dialogs(cx));
        }
        self.schedule_screenshot(window, cx);
        root
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use crate::desktop::{language::Language, records::example};
    use gpui::{
        Bounds, Modifiers, MouseButton, MouseMoveEvent, MouseUpEvent, TestAppContext,
        VisualTestContext,
    };

    fn simulated() -> TestAppContext {
        let test = TestAppContext::builder()
            .with_seed(0)
            .with_text_system(gpui_platform_windows::text_system().unwrap())
            .build();
        test.update(install);
        test
    }

    struct Focused {
        name: String,
        left: f32,
        top: f32,
        bottom: f32,
    }

    /// The control with the focus in the next frame, as a screen reader gets it.
    fn focused(view: &mut VisualTestContext) -> Option<Focused> {
        view.update(|window, cx| {
            window.draw(cx);
            let tree = window.last_a11y_tree_update().unwrap();
            let (_, node) = tree.nodes.iter().find(|(id, _)| *id == tree.focus)?;
            let bounds = node.bounds()?;
            Some(Focused {
                name: node.author_id().or(node.label())?.to_owned(),
                left: bounds.x0 as f32,
                top: bounds.y0 as f32,
                bottom: bounds.y1 as f32,
            })
        })
    }

    #[test]
    fn semibold_text_uses_the_bundled_semibold_face() {
        let semibold: &'static [u8] = include_bytes!("../../fonts/HostGrotesk-Semibold.ttf");
        let regular: &'static [u8] = include_bytes!("../../fonts/HostGrotesk-Text.ttf");
        let text = gpui_platform_windows::text_system().unwrap();
        text.add_fonts(vec![regular.into(), semibold.into()])
            .unwrap();
        for (weight, file) in [
            (FontWeight::NORMAL, regular),
            (FontWeight::MEDIUM, regular),
            (FontWeight::SEMIBOLD, semibold),
            (FontWeight::BOLD, semibold),
        ] {
            let mut font = gpui::font("Host Grotesk");
            font.weight = weight;
            let id = text.font_id(&font).unwrap();
            let found = text.font_data(id).expect("font file");
            assert!((*found.data).as_ref() == file, "{weight:?}");
        }
    }

    #[test]
    fn tab_never_moves_the_focus_out_of_the_visible_page() {
        let tools = ["Open record…", "New capture", "Large view", "Companion"];
        for page in [Page::Settings, Page::Capture, Page::Overlay] {
            let mut test = simulated();
            let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
            view.simulate_scale_factor_change(1.);
            view.simulate_resize(gpui::size(px(940.), px(640.)));
            app.update(&mut test, |app, cx| {
                app.select_page(page);
                cx.notify();
            });
            view.simulate_accessibility_activation();
            test.run_until_parked_with_frame();
            let mut scrolled = false;
            for (key, steps) in [("tab", 70), ("shift-tab", 25)] {
                for step in 1..=steps {
                    view.simulate_keystrokes(key);
                    test.run_until_parked_with_frame();
                    let Some(at) = focused(&mut view) else {
                        continue;
                    };
                    let (area, offset) = app.read_with(&test, |app, _| {
                        let scroll = &app.shell.scroll;
                        (scroll.bounds(), scroll.offset())
                    });
                    scrolled |= offset.y < px(0.);
                    let above = tools.contains(&at.name.as_str()) || at.name.starts_with("Switch");
                    let (top, bottom) = if above || at.left < f32::from(area.left()) {
                        (0., 640.)
                    } else {
                        (f32::from(area.top()), f32::from(area.bottom()))
                    };
                    assert!(
                        at.top >= top - 0.5 && at.bottom <= bottom + 0.5,
                        "{page:?}, {key} {step}: {:?} at {:.0}..{:.0} of {top:.0}..{bottom:.0}",
                        at.name,
                        at.top,
                        at.bottom
                    );
                }
            }
            assert!(scrolled, "{page:?} fits without scrolling");
            test.quit();
        }
    }

    #[test]
    fn a_field_keeps_the_focus_on_enter_and_tab_goes_on_after_escape() {
        let mut test = simulated();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        view.simulate_scale_factor_change(1.);
        view.simulate_resize(gpui::size(px(940.), px(640.)));
        app.update(&mut test, |app, cx| {
            app.select_page(Page::Settings);
            cx.notify();
        });
        view.simulate_accessibility_activation();
        test.run_until_parked_with_frame();
        let mut name = String::new();
        let mut before = String::new();
        for _ in 0..80 {
            view.simulate_keystrokes("tab");
            test.run_until_parked_with_frame();
            before = std::mem::replace(&mut name, focused(&mut view).unwrap().name);
            if name == "settings-fps" {
                break;
            }
        }
        assert_eq!(name, "settings-fps");
        view.simulate_keystrokes("ctrl-a");
        view.simulate_input("60000/1001");
        view.simulate_keystrokes("enter");
        test.run_until_parked_with_frame();
        assert_eq!(focused(&mut view).unwrap().name, name);
        app.read_with(&test, |app, _| assert_eq!(app.prefs.target, 60000. / 1001.));
        view.simulate_keystrokes("escape");
        test.run_until_parked_with_frame();
        assert!(focused(&mut view).is_none_or(|at| at.name != name));
        view.simulate_keystrokes("shift-tab");
        test.run_until_parked_with_frame();
        assert_eq!(focused(&mut view).unwrap().name, before);
        test.quit();
    }

    #[test]
    fn page_keys_scroll_the_page_but_not_behind_a_dialog() {
        let mut test = simulated();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        view.simulate_resize(gpui::size(px(940.), px(640.)));
        test.run_until_parked_with_frame();
        let position = |test: &TestAppContext| {
            app.read_with(test, |app, _| -f32::from(app.shell.scroll.offset().y))
        };
        let end = app.read_with(&test, |app, _| f32::from(app.shell.scroll.max_offset().y));
        assert!(end > 600.);
        let mut last = 0.;
        for key in ["down", "pagedown", "end"] {
            view.simulate_keystrokes(key);
            test.run_until_parked_with_frame();
            assert!(position(&test) > last, "{key}");
            last = position(&test);
        }
        assert_eq!(last, end);
        for key in ["up", "pageup", "home"] {
            view.simulate_keystrokes(key);
            test.run_until_parked_with_frame();
            assert!(position(&test) < last, "{key}");
            last = position(&test);
        }
        assert_eq!(last, 0.);
        view.simulate_keystrokes("ctrl-e pagedown");
        test.run_until_parked_with_frame();
        assert_eq!(position(&test), 0.);
        test.quit();
    }

    #[test]
    fn page_shortcuts_work_on_a_french_keyboard() {
        let mut test = simulated();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        test.run_until_parked_with_frame();
        view.simulate_keystrokes("alt-é"); // the 2 key without Shift
        app.read_with(&test, |s, _| assert_eq!(s.page, Page::Capture));
        for other in ["tab", "a", "€", "", "ß"] {
            assert_eq!(digit_key(other), None, "{other}");
        }
        test.quit();
    }

    #[test]
    fn every_tool_stays_in_one_line_at_any_width_and_in_every_language() {
        let mut test = simulated();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        for width in [940., 1169., 1170., 1300.] {
            view.simulate_resize(gpui::size(px(width), px(640.)));
            for language in Language::ALL {
                for page in Page::ALL {
                    app.update(&mut test, |app, cx| {
                        app.prefs.language = language;
                        app.select_page(page);
                        cx.notify();
                    });
                    test.run_until_parked_with_frame();
                    // The page can repeat a toolbar action using exactly the same text.
                    let mut tools = vec!["toolbar-open-record", "theme-switch"];
                    if page != Page::Capture {
                        tools.push("toolbar-new-capture");
                    }
                    if app.read_with(&test, |app, _| app.can_save()) {
                        tools.extend(["toolbar-save-record", "toolbar-export-record"]);
                    }
                    for name in tools {
                        let at = view
                            .debug_bounds(name)
                            .unwrap_or_else(|| panic!("{page:?} at {width} lacks {name}"));
                        assert!(
                            at.right() <= px(width) && at.top() >= px(0.) && at.bottom() < px(66.),
                            "{page:?} at {width}: {name} {at:?}"
                        );
                    }
                }
            }
        }
        test.quit();
    }

    #[test]
    fn a_narrow_window_names_the_button_that_saves_an_unsaved_copy() {
        let mut test = simulated();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        view.simulate_resize(gpui::size(px(940.), px(640.)));
        test.run_until_parked_with_frame();
        let icon = view.debug_bounds("Save copy").unwrap().size.width;
        app.update(&mut test, |app, cx| {
            app.insert(example(), None, true, true);
            cx.notify();
        });
        test.run_until_parked_with_frame();
        let named = view.debug_bounds("Save copy").unwrap();
        assert!(named.size.width > icon + px(30.), "{icon:?} {named:?}");
        app.update(&mut test, |app, cx| {
            app.select_page(Page::Library);
            cx.notify();
        });
        test.run_until_parked_with_frame();
        assert!(view.debug_bounds("Save copy").is_some());
        // The row of the copy saves it too, also when another record is open.
        assert!(view.debug_bounds("Save").is_some());
        test.quit();
    }

    #[test]
    fn a_narrow_window_says_that_a_file_is_being_written() {
        let folder = tempfile::tempdir().unwrap();
        let mut test = simulated();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        view.simulate_resize(gpui::size(px(940.), px(640.)));
        test.run_until_parked_with_frame();
        assert!(view.debug_bounds("activity").is_none());
        let title = view.debug_bounds("page-title");
        app.update(&mut test, |app, cx| {
            app.prefs.recordings = folder.path().to_owned();
            app.save(app.current.record);
            cx.notify();
        });
        // Nobody asks for the result here, so the job counts as running.
        test.run_until_parked_with_frame();
        let at = view.debug_bounds("activity").unwrap();
        assert!(at.size.width > px(60.) && at.right() < px(940.), "{at:?}");
        assert_eq!(view.debug_bounds("page-title"), title);
        app.update(&mut test, |app, _| {
            while app.jobs.writing() {
                app.jobs.poll();
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        test.quit();
    }

    #[test]
    fn a_replay_does_not_look_like_a_recording() {
        let mut test = simulated();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        view.simulate_scale_factor_change(1.);
        view.simulate_resize(gpui::size(px(940.), px(640.)));
        app.update(&mut test, |app, cx| {
            app.preview_playback_at(12.).unwrap();
            app.select_page(Page::Library);
            cx.notify();
        });
        test.run_until_parked_with_frame();
        let at = view.debug_bounds("session-light").unwrap().center();
        let color = view.update(|window, _| {
            let quads = window.painted_quads();
            let light = quads.iter().rfind(|quad| {
                let center = quad.bounds.center();
                (center.x.0 - f32::from(at.x)).abs() < 1.
                    && (center.y.0 - f32::from(at.y)).abs() < 1.
            });
            light.unwrap().background.as_solid()
        });
        assert_eq!(color, Some(Palette::new(Appearance::Dark).muted));
        test.quit();
    }

    #[test]
    fn a_fractional_reference_rate_fits_the_sidebar() {
        let mut test = simulated();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        view.simulate_resize(gpui::size(px(940.), px(640.)));
        app.update(&mut test, |app, cx| {
            app.prefs.target = 60000. / 1001.;
            cx.notify();
        });
        test.run_until_parked_with_frame();
        let at = view.debug_bounds("59.94").unwrap();
        assert!(at.size.height < px(40.), "{at:?}");
        test.quit();
    }

    #[test]
    fn the_text_of_a_notice_can_be_copied() {
        let mut test = simulated();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        view.simulate_resize(gpui::size(px(940.), px(640.)));
        let message = r"Could not save C:\Recordings\Game.json: Access is denied. (os error 5)";
        app.update(&mut test, |app, cx| {
            app.fail(anyhow::anyhow!(message));
            cx.notify();
        });
        test.run_until_parked_with_frame();
        let at = view.debug_bounds("Copy").unwrap().center();
        view.simulate_mouse_move(at, None, Modifiers::none());
        view.simulate_click(at, Modifiers::none());
        test.run_until_parked_with_frame();
        let copied = test
            .read(|cx| cx.read_clipboard(ClipboardKind::Standard))
            .unwrap();
        assert_eq!(copied.text().as_deref(), Some(message));
        assert!(view.debug_bounds("Copied").is_some());
        app.read_with(&test, |app, _| assert!(app.notice.is_some()));
        test.quit();
    }

    #[test]
    fn a_tooltip_never_covers_the_dialog_its_button_opened() {
        let mut test = simulated();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        view.simulate_resize(gpui::size(px(1300.), px(852.)));
        test.run_until_parked_with_frame();
        view.update(|window, _| window.activate_window());
        let none = Modifiers::none();
        let button: Bounds<Pixels> = view.debug_bounds("Export…").unwrap();
        let at = button.center();
        let wait = |test: &TestAppContext| {
            test.advance_clock(Duration::from_secs(1));
            test.run_until_parked_with_frame();
            test.run_until_parked_with_frame();
        };
        view.simulate_mouse_move(at, None, none);
        wait(&test);
        assert!(view.debug_bounds("Ctrl + E").is_some());
        view.simulate_mouse_down(at, MouseButton::Left, none);
        // The hand moves a little before the dialog is drawn.
        view.update(|window, cx| {
            let up = MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: none,
                click_count: 1,
            };
            let position = at + point(px(1.), px(0.));
            let moved = MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers: none,
            };
            window.dispatch_event(up.to_platform_input(), cx);
            window.dispatch_event(moved.to_platform_input(), cx);
        });
        wait(&test);
        app.read_with(&test, |app, _| assert!(app.export_dialog.is_some()));
        assert!(view.debug_bounds("Ctrl + E").is_none());
        // Back on the page the button explains itself again, until Windows opens a dialog.
        view.simulate_keystrokes("escape");
        test.run_until_parked_with_frame();
        view.simulate_mouse_move(at, None, none);
        wait(&test);
        assert!(view.debug_bounds("Ctrl + E").is_some());
        view.deactivate_window();
        app.update(&mut test, |_, cx| cx.notify());
        wait(&test);
        assert!(view.debug_bounds("Ctrl + E").is_none());
        test.quit();
    }

    #[test]
    fn compact_pages_and_details_stay_offline_and_have_visible_navigation() {
        let mut test = simulated();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        view.simulate_resize(gpui::size(px(940.), px(640.)));
        for page in Page::ALL {
            app.update(&mut test, |app, cx| {
                app.select_page(page);
                cx.notify();
            });
            test.run_until_parked_with_frame();
            for caption in ["page-title", "theme-switch", "nav-Settings", "nav-Library"] {
                let rect = view
                    .debug_bounds(caption)
                    .unwrap_or_else(|| panic!("{page:?} missing {caption}"));
                assert!(
                    rect.left() >= px(0.)
                        && rect.right() <= px(940.)
                        && rect.top() >= px(0.)
                        && rect.bottom() <= px(640.),
                    "{page:?} {caption} {rect:?}"
                );
            }
            app.read_with(&test, |s, _| {
                assert!(!s.live.busy() && !s.jobs.busy() && s.hotkeys.is_none())
            });
        }
        for show in [
            Desktop::show_report,
            Desktop::show_graphs,
            Desktop::show_budgets,
            Desktop::show_consistency,
            Desktop::show_sync,
            Desktop::show_insights,
        ] {
            app.update(&mut test, |app, cx| {
                show(app);
                cx.notify();
            });
            test.run_until_parked_with_frame();
            view.update(|window, _| assert!(!window.painted_quads().is_empty()));
            app.read_with(&test, |s, _| {
                assert!(!s.live.busy() && !s.jobs.busy() && s.hotkeys.is_none())
            });
        }
        test.quit();
    }

    #[test]
    fn page_shortcuts_pause_for_export_and_notices_do_not_displace_the_header() {
        let mut test = simulated();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        view.simulate_resize(gpui::size(px(940.), px(640.)));
        test.run_until_parked_with_frame();
        let initial = view.debug_bounds("page-title").unwrap();
        app.update(&mut test, |s, cx| {
            s.inform("Export finished");
            cx.notify();
        });
        test.run_until_parked_with_frame();
        assert!(view.debug_bounds("Dismiss").is_some());
        assert_eq!(view.debug_bounds("page-title").unwrap(), initial);
        view.simulate_keystrokes("ctrl-e");
        test.run_until_parked_with_frame();
        app.read_with(&test, |s, _| assert!(s.export_dialog.is_some()));
        view.simulate_keystrokes("alt-2");
        app.read_with(&test, |s, _| assert_eq!(s.page, Page::Analysis));
        view.simulate_keystrokes("escape");
        test.run_until_parked_with_frame();
        view.simulate_keystrokes("alt-2");
        app.read_with(&test, |s, _| assert_eq!(s.page, Page::Capture));
        test.quit();
    }

    #[test]
    fn paused_replay_is_inert_on_the_capture_and_overlay_pages() {
        let mut test = simulated();
        let (app, view) = test.add_window_view(|_, _| Desktop::default());
        view.simulate_resize(gpui::size(px(940.), px(640.)));
        app.update(&mut test, |s, _| s.preview_playback_at(12.).unwrap());
        for page in [Page::Capture, Page::Overlay] {
            app.update(&mut test, |s, cx| {
                s.select_page(page);
                cx.notify();
            });
            test.run_until_parked_with_frame();
            app.read_with(&test, |s, _| {
                assert_eq!(s.live.readout.elapsed_s, 12.);
                assert!(
                    s.live.replaying() && !s.live.needs_repaint() && !s.live.hud && !s.jobs.busy()
                );
            });
        }
        test.quit();
    }
}
