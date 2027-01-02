// Adapted from RustBurner. Copyright (c) 2026 Afterglow contributors.
// Distributed under the MIT license in rust/notices/RustBurner-MIT.txt.
//! Shared GPUI controls. All actions run on the window thread.
//!
//! What a page takes from here, so that it can be read aloud, reached with the keyboard and enlarged:
//! - [`px`] for every size. It applies the interface size (Ctrl and +, - or 0). `gpui::px` is for
//!   pictures that keep their size, such as a HUD preview. Compare the window with [`viewport`].
//! - [`label`] for text. Screen readers read it as it stands, except for an [`icon`].
//! - Controls with the same arguments that say different things: [`button`] does something,
//!   [`choice`] is one of several, [`tab`] picks a view, [`latch`] stays pressed, [`toggle`] is a
//!   switch and [`fold`] opens the section below it.
//! - Fields get their caption as a name: `commit_field(id, value, (lang.text("Duration"), "Seconds"), ..)`
//!   and `slider(..).named(caption)`. Read numbers with `app.typed_number(&text, range)`. It knows
//!   the decimal comma, and says what is allowed when it refuses a text.
//! - [`Access`] adds to any element what it lacks: `.help(text)` explains it on hover,
//!   `.reachable(p)` makes a row that can be clicked a tab stop, `.reads(role, text)` names a tile,
//!   a chart or a row of a table, and `.announced(urgent)` reads out a message when it appears.
//!
//! Helpers that call [`label`] for others can be `#[track_caller]`. A screen reader then keeps its
//! place on their text when something appears above it.
use super::Appearance;
use super::Desktop;
use super::crash;
pub(crate) use super::shell::focus;
use gpui::{
    Context, Div, ElementId, FontWeight, Hsla, Role, SharedString, Stateful, Text, div, prelude::*,
};

mod access;
mod fold;
mod scale;
#[cfg(test)]
mod tests;

pub(super) use access::ring_shadows;
pub(crate) use access::{Access, ring, tip};
pub(crate) use fold::fold;
pub(super) use scale::{Zoom, apply_zoom};
pub(crate) use scale::{px, viewport};

struct Colors(Palette);
impl gpui::Global for Colors {}

// Render helpers cannot re-borrow the root entity while GPUI is updating it.
// Take one copy for the whole frame, including controls in nested views.
pub(super) fn begin_frame(p: Palette, cx: &mut gpui::App) {
    cx.set_global(Colors(p));
    access::restart_places();
}

pub(crate) fn colors(cx: &gpui::App) -> Palette {
    cx.global::<Colors>().0
}
pub(crate) fn row() -> Div {
    div().flex().flex_row().items_center().gap(px(8.))
}
pub(crate) fn col() -> Div {
    div().flex().flex_col().gap(px(12.))
}
pub(crate) fn card(p: Palette) -> Div {
    col()
        .w_full()
        .flex_none()
        .rounded(px(16.))
        .p(px(16.))
        .bg(p.panel)
}
#[track_caller]
pub(crate) fn label(text: impl Into<String>, size: f32, color: Hsla) -> Div {
    let text = SharedString::from(text.into());
    let line = div()
        .debug_selector(|| text.to_string())
        .text_size(px(size))
        .line_height(px((size * 1.3).round()))
        .text_color(color);
    // Icon fonts keep their glyphs in the private use area. Nobody can make sense of those by ear.
    if text.chars().all(|c| matches!(c, '\u{e000}'..='\u{f8ff}')) {
        line.child(text)
    } else {
        line.child(Text::new(access::place(), text))
    }
}
/// A glyph of the Windows icon font. What it stands for belongs in the name of its control.
pub(crate) fn icon(glyph: &'static str, size: f32, color: Hsla) -> Div {
    label(glyph, size, color)
        .font_family("Segoe MDL2 Assets")
        .font_weight(FontWeight::NORMAL)
}
pub(crate) fn button(
    id: impl Into<ElementId>,
    text: impl Into<String>,
    selected: bool,
    enabled: bool,
    cx: &mut Context<Desktop>,
    action: impl Fn(&mut Desktop) + 'static,
) -> Stateful<Div> {
    button_with_context(id, text, selected, enabled, cx, move |app, _| action(app))
}
pub(crate) fn button_with_context(
    id: impl Into<ElementId>,
    text: impl Into<String>,
    selected: bool,
    enabled: bool,
    cx: &mut Context<Desktop>,
    action: impl Fn(&mut Desktop, &mut Context<Desktop>) + 'static,
) -> Stateful<Div> {
    let p = colors(cx);
    let text = SharedString::from(text.into());
    let button = row()
        .id(id)
        .debug_selector(|| text.to_string())
        .role(Role::Button)
        .aria_label(text.clone())
        .h(px(34.))
        .px(px(12.))
        .rounded(px(9.))
        .border_1()
        .border_color(if selected { p.accent } else { p.outline })
        .justify_center()
        .flex_none()
        .whitespace_nowrap()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(13.5))
        .line_height(px(18.))
        .bg(if selected { p.accent } else { p.button })
        .text_color(if selected { p.on_selected } else { p.text })
        .child(text);
    if !enabled {
        return button.aria_disabled(true).opacity(0.5);
    }
    button
        .reachable(p)
        .cursor_pointer()
        .when(!selected, |b| {
            b.hover(move |style| style.bg(p.button_hover))
                .active(move |style| style.bg(p.button_pressed))
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            crash::guard(|| action(app, cx));
            cx.notify();
        }))
        .children(focus::mark(cx))
}
/// One of several views of the same page or panel.
pub(crate) fn tab(
    id: impl Into<ElementId>,
    text: impl Into<String>,
    selected: bool,
    enabled: bool,
    cx: &mut Context<Desktop>,
    action: impl Fn(&mut Desktop) + 'static,
) -> Stateful<Div> {
    button(id, text, selected, enabled, cx, action)
        .role(Role::Tab)
        .aria_selected(selected)
}
/// A button that stays pressed until the next click, such as "Fit Y".
pub(crate) fn latch(
    id: impl Into<ElementId>,
    text: impl Into<String>,
    pressed: bool,
    enabled: bool,
    cx: &mut Context<Desktop>,
    action: impl Fn(&mut Desktop) + 'static,
) -> Stateful<Div> {
    button(id, text, pressed, enabled, cx, action).aria_toggled(pressed.into())
}
/// One of several values, of which exactly one is set. It is tinted and outlined, because the
/// solid fill belongs to the button that starts something.
pub(crate) fn choice(
    id: impl Into<ElementId>,
    text: impl Into<String>,
    selected: bool,
    enabled: bool,
    cx: &mut Context<Desktop>,
    action: impl Fn(&mut Desktop) + 'static,
) -> Stateful<Div> {
    let p = colors(cx);
    // Windows tells screen readers that an item is selected only for some roles. A button is none.
    button(id, text, selected, enabled, cx, action)
        .role(Role::RadioButton)
        .aria_toggled(selected.into())
        .when(selected, |one| {
            one.bg(p.chosen())
                .text_color(p.blue)
                .border_1()
                .border_color(p.blue)
        })
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub bg: Hsla,
    pub panel: Hsla,
    pub tile: Hsla,
    /// A tile on the page itself instead of on a panel.
    pub raised: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub border: Hsla,
    /// Buttons lie on the page, on panels and on marked rows. Their colors let some of that through,
    /// so they stand out from each.
    pub button: Hsla,
    pub button_hover: Hsla,
    pub button_pressed: Hsla,
    /// The edge of buttons and fields, with 3:1 to everything that they can lie on.
    pub outline: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub on_selected: Hsla,
    pub gold: Hsla,
    pub green: Hsla,
    pub red: Hsla,
    pub blue: Hsla,
}
impl Palette {
    pub(crate) fn new(mode: Appearance) -> Self {
        let dark = mode == Appearance::Dark;
        let shade = |night, day| Hsla::from(gpui::rgb(if dark { night } else { day }));
        let veil = |night: f32, day: f32| {
            shade(0xd4e4fe, 0x1b3a6b).opacity(if dark { night } else { day })
        };
        Self {
            bg: shade(0x0c0d10, 0xeef0f4),
            panel: shade(0x181a1f, 0xffffff),
            tile: shade(0x26292f, 0xe9ecf2),
            raised: shade(0x26292f, 0xffffff),
            hover: shade(0x333740, 0xdfe3eb),
            pressed: shade(0x20232a, 0xd4dbe6),
            border: shade(0x343841, 0xd6dbe4),
            button: veil(0.13, 0.09),
            button_hover: veil(0.21, 0.15),
            button_pressed: veil(0.08, 0.21),
            outline: shade(0x6c7380, 0x808793),
            text: shade(0xf6f7fb, 0x14171e),
            muted: shade(0xb1b6c1, 0x515a68),
            accent: shade(0xeef1f7, 0x1a1e25),
            on_selected: shade(0x14171c, 0xffffff),
            gold: shade(0xffc66b, 0x805000),
            green: shade(0x77dfaa, 0x03623f),
            red: shade(0xff827b, 0xa72425),
            blue: shade(0x8db8ff, 0x205ab9),
        }
    }

    /// The fill of a chosen option.
    pub(crate) fn chosen(self) -> Hsla {
        self.blue.opacity(0.16)
    }
}
#[track_caller]
pub(crate) fn heading(text: impl Into<String>, p: Palette) -> Div {
    label(text, 17., p.text).font_weight(FontWeight::SEMIBOLD)
}
pub(crate) fn toggle(
    id: impl Into<ElementId>,
    text: impl Into<String>,
    checked: bool,
    enabled: bool,
    cx: &mut Context<Desktop>,
    action: impl Fn(&mut Desktop, bool) + 'static,
) -> Stateful<Div> {
    let p = colors(cx);
    button(id, text, false, enabled, cx, move |app| {
        action(app, !checked)
    })
    .role(Role::Switch)
    .aria_toggled(checked.into())
    .whitespace_normal()
    .min_h(px(34.))
    .h_auto()
    .py(px(6.))
    .justify_between()
    .child(
        row()
            .flex_none()
            .w(px(25.))
            .h(px(15.))
            .px(px(2.))
            .rounded_full()
            .bg(if checked { p.green } else { p.muted })
            .when(checked, |track| track.justify_end())
            .child(div().size(px(11.)).rounded_full().bg(p.bg)),
    )
}
pub(crate) fn input(
    id: impl Into<ElementId>,
    value: impl Into<String>,
    prompt: impl Into<super::input::Prompt>,
    cx: &mut Context<Desktop>,
    action: impl Fn(&mut Desktop, String) + 'static,
) -> Div {
    div()
        .flex()
        .min_w(px(68.))
        .flex_1()
        .child(super::input::field(id, value, prompt, 0., cx, action))
}

/// The backdrop blocks pointer events. Keep the keyboard in the same dialog
/// when it opens and when Tab reaches either end of its controls.
#[derive(IntoElement)]
pub(super) struct Modal(pub(super) gpui::Stateful<Div>);

impl RenderOnce for Modal {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        let handles = window.use_keyed_state("dialog-focus", cx, |_, cx| {
            (
                cx.focus_handle().tab_stop(false),
                cx.focus_handle().tab_stop(false),
                gpui::ScrollHandle::new(),
            )
        });
        let (start, end, scroll) = handles.read(cx).clone();
        focus::dialog(&scroll, cx);
        if !start.contains_focused(window, cx) {
            start.focus(window, cx);
        }
        self.0
            .a11y_synthetic_children(|dialog| dialog.parent_node().set_modal())
            .track_focus(&start)
            .track_scroll(&scroll)
            .tab_group()
            .child(div().size(px(0.)).track_focus(&end))
            .capture_key_down(move |event, window, cx| {
                if event.keystroke.key != "tab" {
                    return;
                }
                if event.keystroke.modifiers.shift {
                    window.focus_prev(cx);
                    if !start.contains_focused(window, cx) {
                        end.focus(window, cx);
                        window.focus_prev(cx);
                    }
                } else {
                    window.focus_next(cx);
                    if !start.contains_focused(window, cx) {
                        start.focus(window, cx);
                        window.focus_next(cx);
                    }
                }
                cx.stop_propagation();
            })
    }
}
