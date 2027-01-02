//! Leaving a text field while an IME is still composing in it, for example the last syllable of a
//! Korean word. The field keeps the text as it stands.
use gpui::{
    App, Bounds, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Global, Pixels,
    Window,
};

/// The IME still has to be told that its composition is over.
struct Ended(bool);
impl Global for Ended {}

/// A field took over the text that an IME was composing in it.
pub(in crate::desktop) fn end_composition(cx: &mut App) {
    cx.set_global(Ended(true));
}

/// Lets the focused field take text, from its paint function.
///
/// GPUI ends a composition only after a frame in which no field takes text. With the focus moving
/// straight from one field to another there is no such frame, and the IME would go on in the second
/// field with the text that the first one kept. So no field takes text in the frame after it.
pub(in crate::desktop) fn take_text<V: EntityInputHandler>(
    focus: &FocusHandle,
    bounds: Bounds<Pixels>,
    field: &Entity<V>,
    window: &mut Window,
    cx: &mut App,
) {
    if cx.try_global::<Ended>().is_some_and(|ended| ended.0) {
        window.on_next_frame(|window, cx| {
            cx.set_global(Ended(false));
            window.refresh();
        });
    } else {
        window.handle_input(focus, ElementInputHandler::new(bounds, field.clone()), cx);
    }
}
