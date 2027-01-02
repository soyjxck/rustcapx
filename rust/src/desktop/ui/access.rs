//! What elements need so that nobody depends on a mouse, or on seeing the window.
use super::{Palette, colors, label, px};
use gpui::{
    AnyView, App, BoxShadow, Context, Div, ElementId, Role, SharedString, Stateful,
    StyleRefinement, Window, accesskit::Live, prelude::*,
};
use std::{
    cell::RefCell,
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    panic::Location,
};

thread_local! {
    /// How many elements each place in the code has made in this frame.
    static PLACES: RefCell<HashMap<Location<'static>, u64>> = RefCell::default();
}

/// Counts from the start again, so that the next frame hands out the same IDs.
pub(super) fn restart_places() {
    PLACES.with_borrow_mut(HashMap::clear);
}

/// An ID for an element that nobody named. Screen readers only see elements with one, and stay with
/// a value as long as its ID does, whatever the value.
#[track_caller]
pub(super) fn place() -> ElementId {
    let place = *Location::caller();
    let count = PLACES.with_borrow_mut(|places| {
        let count = places.entry(place).or_default();
        *count += 1;
        *count
    });
    let mut hash = DefaultHasher::new();
    (place, count).hash(&mut hash);
    ElementId::Integer(hash.finish())
}

/// The one look of the keyboard focus. The ring lies inside the control, where no scroll area cuts
/// it off. A gap keeps it apart from the fill, because that of a selected button is as light or as
/// dark as the ring.
pub(crate) fn ring(p: Palette) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    move |style| style.border_color(p.gold).shadow(ring_shadows(p))
}

/// The same inset for an overlay on a list. A normal border would change the row height.
pub(in crate::desktop) fn ring_shadows(p: Palette) -> Vec<BoxShadow> {
    let inside = |width, color| {
        BoxShadow::new(px(0.), px(0.), color)
            .spread_radius(px(width))
            .inset()
    };
    vec![inside(4., p.bg), inside(2., p.gold)]
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = colors(cx);
        label(self.0.clone(), 13., p.text)
            .max_w(px(500.))
            .whitespace_normal()
            .p(px(10.))
            .rounded(px(10.))
            .bg(p.panel)
            .border_1()
            .border_color(p.border)
            .shadow_md()
    }
}

/// Hover help for `.tooltip(..)`. [`Access::help`] also gives it to screen readers.
pub(crate) fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

pub(crate) trait Access: Sized {
    /// Screen readers skip an element without an ID and a role, with everything that is set on it.
    /// This gives it what is missing.
    fn exposed(self) -> Stateful<Div>;

    /// Explains the element while the pointer rests on it, also where it is disabled. Screen
    /// readers read the text after its name.
    #[track_caller]
    fn help(self, text: impl Into<SharedString>) -> Stateful<Div> {
        let text = text.into();
        self.exposed()
            .aria_description(text.clone())
            .tooltip(tip(text))
    }

    /// What screen readers say for the element as a whole, for example for a row of a table:
    /// `Role::Row` and its values together with the names of their columns.
    #[track_caller]
    fn reads(self, role: Role, text: impl Into<SharedString>) -> Stateful<Div> {
        self.exposed().role(role).aria_label(text)
    }

    /// Screen readers read the text in here as soon as it appears or changes. An urgent one
    /// interrupts them.
    #[track_caller]
    fn announced(self, urgent: bool) -> Stateful<Div> {
        let (role, live) = if urgent {
            (Role::Alert, Live::Assertive)
        } else {
            (Role::Status, Live::Polite)
        };
        // The role alone announces nothing on Windows.
        self.exposed()
            .role(role)
            .a11y_synthetic_children(move |region| region.parent_node().set_live(live))
    }

    /// Lets Tab stop at an element that can be clicked, and shows when it has the focus. It needs
    /// an ID of its own, so that the focus stays with it when others come and go.
    fn reachable(self, p: Palette) -> Stateful<Div> {
        self.exposed()
            .focusable()
            .tab_stop(true)
            .border_1()
            .focus_visible(ring(p))
    }
}

impl Access for Div {
    #[track_caller]
    fn exposed(self) -> Stateful<Div> {
        self.id(place()).exposed()
    }
}

impl Access for Stateful<Div> {
    fn exposed(self) -> Self {
        if self.a11y_role().is_some() {
            self
        } else {
            self.role(Role::Group)
        }
    }
}
