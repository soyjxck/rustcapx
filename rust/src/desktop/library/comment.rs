// Adapted from RustBurner. Copyright (c) 2026 Afterglow contributors.
// Distributed under the MIT license in rust/notices/RustBurner-MIT.txt.
//! The comment field shares the desktop's edit history and native UTF-16 protocol.
//! GPUI's wrapped text layout drives hit testing, the caret and IME placement.
use super::{Desktop, EditDetails, Id, colors, ring};
use crate::desktop::input::{Buffer, end_composition, take_text};
use crate::desktop::ui::{focus, px};
use gpui::{
    App, Bounds, ClipboardItem, ClipboardKind, Context, CursorStyle, EntityInputHandler,
    FocusHandle, HighlightStyle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Role, ScrollHandle, StyledText, Subscription, TextLayout,
    UTF16Selection, WeakEntity, Window, canvas, div, fill, point, prelude::*, size,
};
use std::ops::Range;

const LIMIT: usize = 8192;

#[derive(IntoElement)]
pub(super) struct Field {
    record: Id,
    text: String,
    name: &'static str,
    desktop: WeakEntity<Desktop>,
}

pub(super) fn field(details: &EditDetails, name: &'static str, cx: &Context<Desktop>) -> Field {
    Field {
        record: details.id,
        text: details.comment.clone(),
        name,
        desktop: cx.weak_entity(),
    }
}

struct Editor {
    record: Id,
    desktop: WeakEntity<Desktop>,
    buffer: Buffer,
    focus: FocusHandle,
    _blur: Subscription,
    layout: Option<TextLayout>,
    scroll: ScrollHandle,
    reveal: bool,
    selecting: bool,
}

impl RenderOnce for Field {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = ("library-comment", self.record);
        let state = window.use_keyed_state(id, cx, |window, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            let blur = cx.on_blur(&focus, window, |editor: &mut Editor, window, cx| {
                editor.selecting = false;
                // While another window is in front, the IME keeps what it is composing here.
                if !editor.focus.is_focused(window) {
                    editor.finish(window, cx);
                }
                cx.notify();
            });
            Editor {
                record: self.record,
                desktop: self.desktop,
                buffer: Buffer::multiline(),
                focus,
                _blur: blur,
                layout: None,
                scroll: ScrollHandle::new(),
                reveal: false,
                selecting: false,
            }
        });
        let p = colors(cx);
        state.update(cx, |editor, _| editor.buffer.sync(self.text));
        let editor = state.read(cx);
        let focus = editor.focus.clone();
        let value = &editor.buffer.text;
        let mut text = StyledText::new(if value.is_empty() {
            " ".to_owned()
        } else {
            value.clone()
        });
        if focus.is_focused(window) {
            let selected = editor
                .buffer
                .marked
                .clone()
                .unwrap_or_else(|| editor.buffer.selection());
            if !selected.is_empty() {
                text = text.with_highlights([(
                    selected,
                    HighlightStyle {
                        background_color: Some(p.blue.opacity(0.33)),
                        ..Default::default()
                    },
                )]);
            }
        }
        let layout = text.layout().clone();
        div()
            .id(id)
            .debug_selector(|| "library-comment".into())
            .track_focus(&focus)
            .role(Role::MultilineTextInput)
            .aria_label(self.name)
            .aria_value(value.clone())
            .cursor(CursorStyle::IBeam)
            .w_full()
            .h(px(96.))
            .flex_none()
            .rounded(px(9.))
            .border_1()
            .border_color(p.outline)
            .bg(p.bg)
            .focus(ring(p))
            .py(px(7.))
            .px(px(9.))
            .on_key_down(window.listener_for(&state, Editor::key))
            .on_mouse_down(
                MouseButton::Left,
                window.listener_for(&state, Editor::click),
            )
            .on_mouse_down_out(window.listener_for(&state, |editor, _, window, cx| {
                if editor.focus.is_focused(window) {
                    // Before a button's click can read the draft.
                    editor.finish(window, cx);
                    window.blur(cx);
                }
            }))
            .child(
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("library-comment-lines")
                            .size_full()
                            .track_scroll(&editor.scroll)
                            .overflow_y_scroll()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .text_color(p.text)
                            .whitespace_normal()
                            .child(text),
                    )
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, cx| {
                                take_text(&focus, bounds, &state, window, cx);
                                state.update(cx, |editor, _| {
                                    if focus.is_focused(window) {
                                        editor.paint_caret(&layout, bounds, window, p.accent);
                                    }
                                    editor.layout = Some(layout);
                                });
                                // Continue selecting while dragging outside the field's clipped bounds.
                                let drag = state.clone();
                                window.on_mouse_event(
                                    move |ev: &MouseMoveEvent, phase, window, cx| {
                                        if phase.bubble()
                                            && ev.dragging()
                                            && drag.read(cx).selecting
                                        {
                                            drag.update(cx, |editor, cx| {
                                                editor.buffer.head = editor.hit(ev.position);
                                                editor.moved(window, cx);
                                            });
                                        }
                                    },
                                );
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
                        .absolute()
                        .inset_0(),
                    ),
            )
            .children(focus::mark(cx))
    }
}

/// Limit the inserted text, never the trailing part of an existing comment.
/// The native range is in UTF-16 units but the record limit counts characters.
fn replace(
    buffer: &mut Buffer,
    range: Option<Range<usize>>,
    value: &str,
    marked: bool,
    selected: Option<Range<usize>>,
) {
    let target = range
        .clone()
        .map(|r| buffer.bytes(r))
        .or_else(|| buffer.marked.clone())
        .unwrap_or_else(|| buffer.selection());
    let retained =
        buffer.text[..target.start].chars().count() + buffer.text[target.end..].chars().count();
    let mut value = value.replace("\r\n", "\n");
    if let Some((end, _)) = value.char_indices().nth(LIMIT.saturating_sub(retained)) {
        value.truncate(end);
    }
    buffer.replace(range, &value, marked, selected);
}

impl Editor {
    fn finish(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.buffer.marked.take().is_some() {
            end_composition(cx);
            self.changed(window, cx);
        }
    }

    fn moved(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.reveal = true;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.reveal = true;
        self.layout = None;
        if let Some(value) = self.buffer.take_change() {
            let _ = self.desktop.update(cx, |app, cx| {
                if let Some(draft) = &mut app.edit_dialog
                    && draft.id == self.record
                {
                    draft.comment = value;
                    cx.notify();
                }
            });
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn paint_caret(
        &mut self,
        layout: &TextLayout,
        viewport: Bounds<Pixels>,
        window: &mut Window,
        color: gpui::Hsla,
    ) {
        let Some(at) = layout.position_for_index(self.buffer.head) else {
            return;
        };
        let height = layout.line_height();
        if std::mem::take(&mut self.reveal) {
            let dy = (viewport.top() - at.y).max(px(0.))
                + (viewport.bottom() - at.y - height).min(px(0.));
            if dy != px(0.) {
                self.scroll
                    .set_offset(self.scroll.offset() + point(px(0.), dy));
                window.request_animation_frame();
            }
        }
        if self.buffer.selection().is_empty() {
            window.paint_quad(fill(Bounds::new(at, size(px(1.5), height)), color));
        }
    }

    fn hit(&self, at: Point<Pixels>) -> usize {
        let Some(layout) = &self.layout else {
            return self.buffer.text.len();
        };
        let index = layout.index_for_position(at).unwrap_or_else(|i| i);
        self.buffer.text.floor_char_boundary(index)
    }

    fn vertical(&mut self, key: &str, shift: bool) {
        let Some(layout) = &self.layout else { return };
        let Some(mut at) = layout.position_for_index(self.buffer.head) else {
            return;
        };
        match key {
            "up" => at.y -= layout.line_height(),
            "down" => at.y += layout.line_height(),
            "home" => at.x = layout.bounds().left(),
            "end" => at.x = layout.bounds().right(),
            _ => return,
        }
        self.buffer.head = self.hit(at);
        if !shift {
            self.buffer.anchor = self.buffer.head;
        }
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
            "enter" => self.replace_text_in_range(None, "\n", window, cx),
            "up" | "down" => self.vertical(key, mods.shift),
            "home" | "end" if !mods.control => self.vertical(key, mods.shift),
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
            "escape" => window.blur(cx),
            "tab" => {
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
        let at = self.hit(ev.position);
        self.selecting = ev.click_count == 1;
        self.buffer.click(at, ev.click_count, ev.modifiers.shift);
        self.moved(window, cx);
        cx.stop_propagation();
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
        replace(&mut self.buffer, range, text, false, None);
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
        replace(&mut self.buffer, range, text, true, selection);
        self.changed(window, cx);
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = self.buffer.bytes(range);
        let from = layout.position_for_index(range.start)?;
        let to = layout.position_for_index(range.end)?;
        let x = |x: Pixels| x.clamp(bounds.left(), bounds.right());
        let right = if from.y == to.y {
            x(to.x)
        } else {
            bounds.right()
        };
        Some(Bounds::from_corners(
            point(x(from.x).min(right), from.y),
            point(x(from.x).max(right), from.y + layout.line_height()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.buffer.text[..self.hit(at)].encode_utf16().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiline_paste_and_ime_keep_line_breaks_and_the_unselected_suffix() {
        let mut b = Buffer::multiline();
        b.sync("A🚀Z".into());
        replace(&mut b, Some(1..3), "a\r\nb", false, None);
        assert_eq!(b.take_change().as_deref(), Some("Aa\nbZ"));
        replace(&mut b, Some(3..4), "字", true, None);
        assert!(b.take_change().is_none());
        replace(&mut b, None, &"🚀".repeat(LIMIT), false, None);
        assert_eq!(b.text.chars().count(), LIMIT);
        assert!(b.text.starts_with("Aa\n🚀") && b.text.ends_with('Z'));
        b.history(false);
        assert_eq!(b.text, "Aa\nbZ");
    }
}
