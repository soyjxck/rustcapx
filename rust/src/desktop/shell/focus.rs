//! Keep the focused control in view. GPUI moves the focus with Tab but leaves the scroll position
//! alone, and nothing tells where the focused element is. So once the keyboard has moved the
//! focus, every control marks its place while the next frame is drawn.
use gpui::{
    App, Bounds, FocusHandle, Global, Pixels, ScrollHandle, Window, canvas, point, prelude::*, px,
    size,
};
use std::{cell::RefCell, rc::Rc};

/// Space left between a control and the edge of its scroll area.
const MARGIN: Pixels = px(12.);

struct Control {
    mark: FocusHandle,
    bounds: Bounds<Pixels>,
    /// The part of the window that the areas around the control leave visible.
    clip: Bounds<Pixels>,
}

#[derive(Default)]
struct Places {
    controls: Vec<Control>,
    areas: Vec<ScrollHandle>,
    dialog: Option<ScrollHandle>,
}

/// Present only while the frame after such a move is drawn.
#[derive(Default)]
struct Survey(Option<Rc<RefCell<Places>>>);
impl Global for Survey {}

fn survey(cx: &App) -> Option<&Rc<RefCell<Places>>> {
    cx.try_global::<Survey>()?.0.as_ref()
}

/// Marks a control that Tab can reach. Add it to the children of the control.
pub(crate) fn mark(cx: &mut App) -> Option<impl IntoElement + use<>> {
    let places = Rc::clone(survey(cx)?);
    let mark = cx.focus_handle();
    Some(
        canvas(
            move |bounds, window, cx| {
                // The control contains this handle and so can be recognized if it has the focus.
                window.set_focus_handle(&mark, cx);
                let clip = window.content_mask().bounds;
                places
                    .borrow_mut()
                    .controls
                    .push(Control { mark, bounds, clip });
            },
            |_, (), _, _| (),
        )
        .absolute()
        .inset_0(),
    )
}

/// Names a scroll area that follows the focus.
pub(crate) fn area(scroll: &ScrollHandle, cx: &App) {
    if let Some(places) = survey(cx) {
        places.borrow_mut().areas.push(scroll.clone());
    }
}

/// Like [`area`], for the dialog that covers all others.
pub(crate) fn dialog(scroll: &ScrollHandle, cx: &App) {
    if let Some(places) = survey(cx) {
        places.borrow_mut().dialog = Some(scroll.clone());
    }
}

/// Call before the frame is built. [`reveal`] has to follow once it is drawn.
pub(super) fn begin(cx: &mut App) {
    cx.set_global(Survey(Some(Rc::default())));
}

/// Scrolls the focused control into view. True if anything moved.
pub(super) fn reveal(window: &Window, cx: &mut App) -> bool {
    let Some(places) = cx.global_mut::<Survey>().0.take() else {
        return false;
    };
    let Places {
        controls,
        mut areas,
        dialog,
    } = places.take();
    if let Some(dialog) = dialog {
        areas = vec![dialog];
    }
    let Some(Control {
        mut bounds, clip, ..
    }) = controls
        .into_iter()
        .find(|control| control.mark.within_focused(window, cx))
    else {
        return false;
    };
    // A list moves first, then the page that contains it.
    areas.sort_by_key(|area| area.bounds().size.height);
    let mut moved = false;
    for area in areas {
        let (view, offset, hidden) = (area.bounds(), area.offset(), area.max_offset());
        if !holds(view, offset, hidden, bounds, clip) {
            continue;
        }
        let next = point(
            (offset.x + shift(bounds.left(), bounds.right(), view.left(), view.right()))
                .clamp(-hidden.x, px(0.)),
            (offset.y + shift(bounds.top(), bounds.bottom(), view.top(), view.bottom()))
                .clamp(-hidden.y, px(0.)),
        );
        if next != offset {
            area.set_offset(next);
            bounds.origin += next - offset;
            moved = true;
        }
    }
    moved
}

/// Whether a scroll area contains a control. The hidden end of a long list lies where the page
/// shows the controls below it, but the list does not clip those.
fn holds(
    view: Bounds<Pixels>,
    offset: gpui::Point<Pixels>,
    hidden: gpui::Point<Pixels>,
    control: Bounds<Pixels>,
    clip: Bounds<Pixels>,
) -> bool {
    let content = Bounds::new(
        view.origin + offset,
        size(view.size.width + hidden.x, view.size.height + hidden.y),
    )
    .dilate(px(1.));
    let view = view.dilate(px(1.));
    clip.left() >= view.left()
        && clip.right() <= view.right()
        && clip.top() >= view.top()
        && control.top() >= content.top()
        && control.bottom() <= content.bottom()
}

/// How far `from..to` has to move to lie in `start..end`. If it is larger, its beginning counts.
fn shift(from: Pixels, to: Pixels, start: Pixels, end: Pixels) -> Pixels {
    let margin = MARGIN.min((end - start - (to - from)) / 2.).max(px(0.));
    if from < start + margin {
        start + margin - from
    } else if to > end - margin {
        (end - margin - to).max(start + margin - from)
    } else {
        px(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_moves_only_by_what_is_hidden() {
        let in_view = |from, to| shift(px(from), px(to), px(100.), px(500.));
        assert_eq!(in_view(200., 234.), px(0.));
        assert_eq!(in_view(480., 514.), px(-26.));
        assert_eq!(in_view(60., 94.), px(52.));
        // Taller than the area: from below its top comes into view, from above too.
        assert_eq!(in_view(450., 950.), px(-350.));
        assert_eq!(in_view(40., 540.), px(60.));
    }

    #[test]
    fn a_control_below_a_list_does_not_belong_to_the_list() {
        let bounds = |x, y, w, h| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let (page, list) = (
            bounds(200., 60., 700., 500.),
            bounds(216., 100., 668., 150.),
        );
        let at = point(px(0.), px(0.));
        let hidden = point(px(0.), px(400.));
        let row = bounds(216., 300., 668., 34.);
        let below = bounds(216., 300., 200., 34.);
        assert!(holds(list, at, hidden, row, list));
        assert!(!holds(list, at, hidden, below, page));
        assert!(holds(page, at, hidden, below, page));
        // The toolbar above the page is clipped by the window alone.
        let window = bounds(0., 0., 940., 640.);
        assert!(!holds(
            page,
            at,
            hidden,
            bounds(216., 10., 90., 34.),
            window
        ));
    }
}
