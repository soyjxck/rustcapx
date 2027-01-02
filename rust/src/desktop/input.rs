// Adapted from RustBurner. Copyright (c) 2026 Afterglow contributors.
// Distributed under the MIT license in rust/notices/RustBurner-MIT.txt.
//! Native GPUI controls. Per-element state lasts only while that field is mounted.
mod edit;
mod ime;
mod number;
use super::{
    Desktop,
    ui::{colors, focus, px, ring},
};
pub(super) use edit::Buffer;
mod slider;
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, ClipboardKind, ContentMask, CursorStyle, ElementId,
    EntityInputHandler, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Role, ShapedLine, Subscription, TextAlign, TextRun,
    UTF16Selection, Window, canvas, div, fill, point, prelude::*, size,
};
pub(super) use ime::{end_composition, take_text};
pub(super) use number::{number, short};
pub(super) use slider::slider;
use std::{ops::Range, rc::Rc};

type Change<T> = Rc<dyn Fn(T, &mut App)>;

fn change<T: 'static>(
    cx: &Context<Desktop>,
    action: impl Fn(&mut Desktop, T) + 'static,
) -> Change<T> {
    let target = cx.weak_entity();
    Rc::new(move |value, cx| {
        let _ = target.update(cx, |app, cx| {
            action(app, value);
            cx.notify();
        });
    })
}

/// What a field is called and what goes into it, such as `("Duration", "Seconds")`. Screen readers
/// say both, the empty field shows the second. A single text that reads as a name can be both.
pub(crate) struct Prompt {
    name: String,
    example: String,
}

impl From<String> for Prompt {
    fn from(text: String) -> Self {
        Self {
            name: text.clone(),
            example: text,
        }
    }
}

impl From<&str> for Prompt {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl<N: Into<String>, E: Into<String>> From<(N, E)> for Prompt {
    fn from((name, example): (N, E)) -> Self {
        Self {
            name: name.into(),
            example: example.into(),
        }
    }
}

/// A single-line text control that publishes each edit.
pub(crate) fn field(
    id: impl Into<ElementId>,
    value: impl Into<String>,
    prompt: impl Into<Prompt>,
    width: f32,
    cx: &mut Context<Desktop>,
    on_change: impl Fn(&mut Desktop, String) + 'static,
) -> AnyElement {
    Field {
        id: id.into(),
        value: value.into(),
        prompt: prompt.into(),
        width,
        deferred: false,
        publish: change(cx, on_change),
    }
    .into_any_element()
}

/// Numeric edits can pass through incomplete states, e.g. "-" or "12.".
/// Keep those private until Enter or focus loss. Escape discards the draft.
/// A width of zero shares the remaining row space with other flexible fields.
pub(crate) fn commit_field(
    id: impl Into<ElementId>,
    value: impl Into<String>,
    prompt: impl Into<Prompt>,
    width: f32,
    cx: &mut Context<Desktop>,
    on_commit: impl Fn(&mut Desktop, String) + 'static,
) -> AnyElement {
    Field {
        id: id.into(),
        value: value.into(),
        prompt: prompt.into(),
        width,
        deferred: true,
        publish: change(cx, on_commit),
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct Field {
    id: ElementId,
    value: String,
    prompt: Prompt,
    width: f32,
    deferred: bool,
    publish: Change<String>,
}

struct Editor {
    focus: FocusHandle,
    _blur: Subscription,
    buffer: Buffer,
    deferred: bool,
    publish: Change<String>,
    line: Option<ShapedLine>,
    origin: Pixels,
    offset: Pixels,
    selecting: bool,
}

impl RenderOnce for Field {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |window, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            let blur = cx.on_blur(&focus, window, |editor: &mut Editor, window, cx| {
                // While another window is in front, the IME keeps what it is composing here.
                if editor.buffer.marked.is_none() || !editor.focus.is_focused(window) {
                    editor.finish(cx);
                }
            });
            Editor {
                focus,
                _blur: blur,
                buffer: Buffer::default(),
                deferred: self.deferred,
                publish: self.publish.clone(),
                line: None,
                origin: px(0.),
                offset: px(0.),
                selecting: false,
            }
        });
        let (focus, text) = state.update(cx, |editor, _| {
            editor.publish = self.publish;
            editor.deferred = self.deferred;
            editor.buffer.sync(self.value);
            (editor.focus.clone(), editor.buffer.text.clone())
        });
        let p = colors(cx);
        let id = self.id.to_string();
        let Prompt { name, example } = self.prompt;
        div()
            .id(self.id)
            .track_focus(&focus)
            .role(Role::TextInput)
            .aria_label(if name.is_empty() { id.clone() } else { name })
            .accessibility_id(id)
            .aria_value(text)
            .aria_placeholder(example.clone())
            .cursor(CursorStyle::IBeam)
            .bg(p.bg)
            .rounded(if self.deferred { px(16.) } else { px(9.) })
            .when(self.deferred, |field| {
                field.font_weight(gpui::FontWeight::MEDIUM)
            })
            .border_1()
            .border_color(p.outline)
            .focus(ring(p))
            .h(px(32.))
            .when(self.width > 0., |field| field.w(px(self.width)).flex_none())
            .when(self.width == 0., |field| field.flex_1().min_w(px(65.)))
            .px(px(9.))
            .on_key_down(window.listener_for(&state, Editor::key))
            .on_mouse_down(
                MouseButton::Left,
                window.listener_for(&state, Editor::click),
            )
            .on_mouse_down_out(window.listener_for(&state, |editor, _, window, cx| {
                if editor.focus.is_focused(window) {
                    // Publish before a button's subsequent click can read the old draft.
                    editor.finish(cx);
                    window.blur(cx);
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        take_text(&focus, bounds, &state, window, cx);
                        state.update(cx, |editor, cx| editor.paint(bounds, &example, window, cx));
                        // Continue selecting while dragging outside the field's clipped bounds.
                        let drag = state.clone();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                            if phase.bubble() && ev.dragging() && drag.read(cx).selecting {
                                drag.update(cx, |editor, cx| {
                                    editor.buffer.head = editor.hit(ev.position.x);
                                    editor.moved(window, cx);
                                });
                            }
                        });
                        window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                            if phase.capture()
                                && ev.button == MouseButton::Left
                                && state.read(cx).selecting
                            {
                                state.update(cx, |editor, _| editor.selecting = false);
                            }
                        });
                    },
                )
                .size_full(),
            )
            .children(focus::mark(cx))
    }
}

impl Editor {
    fn moved(&self, window: &Window, cx: &mut Context<Self>) {
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn publish(&mut self, cx: &mut Context<Self>) {
        if let Some(value) = self.buffer.take_change() {
            (self.publish)(value, cx);
        }
    }

    fn changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.deferred && self.buffer.marked.is_none() {
            self.publish(cx);
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        self.selecting = false;
        if self.buffer.marked.take().is_some() {
            end_composition(cx);
        }
        self.publish(cx);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let mods = keystroke.modifiers;
        if event.prefer_character_input || mods.alt || mods.platform || self.buffer.marked.is_some()
        {
            return;
        }
        let key = keystroke.key.as_str();
        let b = &mut self.buffer;
        match key {
            "a" if mods.control => b.select(0..b.text.len()),
            "z" | "y" if mods.control => {
                b.history(key == "y" || mods.shift);
                self.changed(window, cx);
            }
            "home" | "end" | "left" | "right" => {
                b.navigate(key, mods.control, mods.shift);
            }
            "v" if mods.control => {
                self.clipboard_paste(window, cx);
            }
            "insert" if mods.shift && !mods.control => {
                self.clipboard_paste(window, cx);
            }
            "c" | "x" | "insert" if mods.control => {
                if !b.selection().is_empty() {
                    cx.write_clipboard(
                        ClipboardKind::Standard,
                        ClipboardItem::new_string(b.text[b.selection()].to_string()),
                    );
                    if key == "x" {
                        b.replace(None, "", false, None);
                        self.changed(window, cx);
                    }
                }
            }
            "backspace" | "delete" => {
                if b.selection().is_empty() {
                    b.navigate(
                        if key == "delete" { "right" } else { "left" },
                        mods.control,
                        true,
                    );
                }
                b.replace(None, "", false, None);
                self.changed(window, cx);
            }
            "enter" => self.finish(cx),
            "escape" => {
                b.revert();
                self.finish(cx);
                window.blur(cx);
            }
            "tab" => {
                self.finish(cx);
                if mods.shift {
                    window.focus_prev(cx)
                } else {
                    window.focus_next(cx)
                }
            }
            // Printable input arrives once, through GPUI's native text handler (including AltGr).
            _ => return,
        }
        self.moved(window, cx);
        cx.stop_propagation();
    }

    fn clipboard_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_clipboard(ClipboardKind::Standard) {
            self.paste(item, window, cx);
        }
    }

    fn click(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        window.request_virtual_keyboard();
        let at = self.hit(ev.position.x);
        self.selecting = ev.click_count == 1;
        self.buffer.click(at, ev.click_count, ev.modifiers.shift);
        self.moved(window, cx);
        cx.stop_propagation();
    }

    fn hit(&self, x: Pixels) -> usize {
        self.line
            .as_ref()
            .filter(|line| line.text.as_str() == self.buffer.text)
            .map_or(self.buffer.text.len(), |line| {
                line.closest_index_for_x(x - self.origin)
            })
    }

    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        placeholder: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        let p = colors(cx);
        let empty = self.buffer.text.is_empty();
        let value = if empty {
            placeholder
        } else {
            &self.buffer.text
        };
        let run = TextRun {
            len: value.len(),
            font: window.text_style().font(),
            color: if empty { p.muted } else { p.text },
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(value.to_owned().into(), px(14.), &[run], None);
        let focused = self.focus.is_focused(window);
        let caret = line.x_for_index(self.buffer.head);
        let available = (bounds.size.width - px(2.)).max(px(0.));
        self.offset = if focused && !empty {
            self.offset
                .min(caret)
                .min(line.width() - available)
                .max(caret - available)
                .max(px(0.))
        } else {
            px(0.)
        };
        // Keep paint, hit testing, selection and IME coordinates on the same origin.
        let inset = if self.deferred {
            ((available - line.width()) * 0.5).max(px(0.))
        } else {
            px(0.)
        };
        self.origin = bounds.left() + inset - self.offset;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let range_bounds = |r: Range<usize>| {
                let x1 = line.x_for_index(r.start);
                let x2 = line.x_for_index(r.end);
                Bounds::new(
                    point(self.origin + x1.min(x2), bounds.center().y - px(9.)),
                    size((x2 - x1).abs().max(px(1.5)), px(18.)),
                )
            };
            if focused {
                let selection = self.buffer.selection();
                let color = if selection.is_empty() {
                    p.accent
                } else {
                    p.accent.opacity(0.32)
                };
                window.paint_quad(fill(range_bounds(selection), color));
                if let Some(marked) = &self.buffer.marked {
                    let mut underline = range_bounds(marked.clone());
                    underline.origin.y = underline.bottom();
                    underline.size.height = px(1.);
                    window.paint_quad(fill(underline, p.accent));
                }
            }
            let _ = line.paint(
                point(self.origin, bounds.top()),
                bounds.size.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        });
        self.line = Some(line);
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = self.buffer.bytes(range);
        *adjusted = Some(self.buffer.utf16(bytes.clone()));
        Some(self.buffer.text[bytes].to_string())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.utf16(self.buffer.selection()),
            reversed: self.buffer.head < self.buffer.anchor,
        })
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.buffer.text.encode_utf16().count())
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer.select(self.buffer.bytes(range));
        self.moved(window, cx);
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buffer
            .marked
            .clone()
            .map(|range| self.buffer.utf16(range))
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.marked = None;
        self.changed(window, cx);
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer.replace(range, text, false, None);
        self.changed(window, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer.replace(range, text, true, selection);
        self.changed(window, cx);
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.line.as_ref()?;
        let bytes = self.buffer.bytes(range);
        let x = |i| (self.origin + line.x_for_index(i)).clamp(bounds.left(), bounds.right());
        let (a, b) = (x(bytes.start), x(bytes.end));
        Some(Bounds::from_corners(
            point(a.min(b), bounds.top()),
            point(a.max(b), bounds.bottom()),
        ))
    }
    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.buffer.text[..self.hit(at.x)].encode_utf16().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[gpui::test]
    fn leaving_a_field_keeps_the_text_still_being_composed(cx: &mut gpui::TestAppContext) {
        let published = Rc::new(RefCell::new(String::new()));
        let seen = published.clone();
        let editor = cx.new(|cx| Editor {
            focus: cx.focus_handle(),
            _blur: Subscription::new(|| {}),
            buffer: Buffer::default(),
            deferred: false,
            publish: Rc::new(move |value: String, _: &mut App| *seen.borrow_mut() = value),
            line: None,
            origin: px(0.),
            offset: px(0.),
            selecting: false,
        });
        editor.update(cx, |editor, cx| {
            editor.buffer.replace(None, "게", false, None);
            editor.publish(cx);
            editor.buffer.replace(None, "임", true, None);
            editor.finish(cx);
        });
        assert_eq!(*published.borrow(), "게임");
    }

    /// The comment of the edit dialog has an editor of its own. Both hand the focus to each other.
    #[cfg(debug_assertions)]
    #[test]
    fn a_composition_ends_before_the_next_field_takes_text() {
        use gpui::{Modifiers, PlatformWindow as _, TestAppContext, VisualTestContext};

        let mut test = TestAppContext::builder()
            .with_seed(0)
            .with_text_system(gpui_platform_windows::text_system().unwrap())
            .build();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        view.simulate_scale_factor_change(1.);
        view.simulate_resize(size(px(1300.), px(852.)));
        view.simulate_accessibility_activation();
        app.update(&mut test, |app, cx| {
            app.select_page(crate::desktop::Page::Library);
            cx.notify();
        });
        test.run_until_parked_with_frame();

        // The node of the button or field with this name.
        let at = |view: &mut VisualTestContext, name: &str| {
            view.update(|window, cx| {
                window.draw(cx);
                let tree = window.last_a11y_tree_update().unwrap();
                let node = tree.nodes.iter().find(|(_, n)| {
                    n.label() == Some(name)
                        && matches!(
                            n.role(),
                            Role::Button | Role::TextInput | Role::MultilineTextInput
                        )
                });
                let bounds = node.unwrap_or_else(|| panic!("no {name}")).1.bounds();
                let b = bounds.unwrap();
                let middle = |a: f64, b: f64| px(((a + b) / 2.) as f32);
                point(middle(b.x0, b.x1), middle(b.y0, b.y1))
            })
        };
        let value = |view: &mut VisualTestContext, name: &str| {
            view.update(|window, cx| {
                window.draw(cx);
                let tree = window.last_a11y_tree_update().unwrap();
                let node = tree.nodes.iter().find(|(_, n)| {
                    n.label() == Some(name)
                        && matches!(
                            n.role(),
                            Role::Button | Role::TextInput | Role::MultilineTextInput
                        )
                });
                node.unwrap().1.value().unwrap_or_default().to_owned()
            })
        };
        let none = Modifiers::none();
        let edit = at(&mut view, "Edit");
        view.simulate_click(edit, none);
        test.run_until_parked_with_frame();

        for (first, second, title, comment) in [
            ("Title", "Comment", "게임", ""),
            ("Comment", "Title", "게임", "게임"),
        ] {
            let from = at(&mut view, first);
            view.simulate_click(from, none);
            view.simulate_keystrokes("ctrl-a backspace");
            test.run_until_parked_with_frame();
            // What an IME sends for two syllables, the second of which can still change.
            let mut native = view.platform_window();
            let mut handler = native.take_input_handler().expect("a focused field");
            handler.replace_and_mark_text_in_range(None, "게", None);
            handler.replace_text_in_range(None, "게");
            handler.replace_and_mark_text_in_range(None, "임", None);
            native.set_input_handler(handler);
            test.run_until_parked_with_frame();

            let to = at(&mut view, second);
            view.simulate_click(to, none);
            // Mouse-down changes focus. GPUI draws that change before dispatching
            // mouse-up, so inspect the handler now. A further display tick already
            // belongs to the new field.
            let mut native = view.platform_window();
            let handler = native.take_input_handler();
            let waiting = handler.is_none();
            if let Some(handler) = handler {
                native.set_input_handler(handler);
            }
            test.run_until_parked_with_frame();
            test.run_until_parked_with_frame();
            assert!(waiting, "{second} took over the composition of {first}");
            assert_eq!(value(&mut view, "Title"), title);
            assert_eq!(value(&mut view, "Comment"), comment);
            view.simulate_input("x");
            test.run_until_parked_with_frame();
            assert!(value(&mut view, second).ends_with('x'), "{second} is deaf");
            view.simulate_keystrokes("backspace");
            test.run_until_parked_with_frame();
        }
        test.quit();
    }
}
