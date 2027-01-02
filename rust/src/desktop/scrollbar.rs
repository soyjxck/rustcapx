// Adapted from RustBurner. Copyright (c) 2026 Afterglow contributors.
// Distributed under the MIT license in rust/notices/RustBurner-MIT.txt.
//! Draw the page scrollbar in the existing right margin. Reading the scroll
//! bounds after layout keeps the thumb in sync on resize and on the first frame.
use super::ui::px;
use gpui::{
    Bounds, CursorStyle, HitboxBehavior, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, ScrollHandle, Window, canvas, fill, point, prelude::*, size,
};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Default)]
pub(super) struct Scrollbar {
    grab: Rc<Cell<Option<Pixels>>>,
}

impl Scrollbar {
    pub fn draw(
        &self,
        scroll: &ScrollHandle,
        margin: f32,
        color: Hsla,
    ) -> impl IntoElement + use<> {
        let grab = self.grab.clone();
        let scroll = scroll.clone();
        canvas(
            move |_, window, cx| {
                super::ui::focus::area(&scroll, cx);
                let viewport = scroll.bounds();
                let height = viewport.size.height;
                let max = scroll.max_offset().y;
                if max <= px(0.) || height <= px(24.) {
                    grab.set(None);
                    return None;
                }
                let track = Bounds::new(
                    point(viewport.right(), viewport.top()),
                    size(px(margin), height),
                );
                let hit = window.insert_hitbox(track, HitboxBehavior::Normal);
                Some((hit, scroll.clone(), grab.clone(), max))
            },
            move |_, data, window, _| {
                let Some((hit, scroll, grab, max)) = data else {
                    return;
                };
                let track = hit.bounds;
                let height = track.size.height;
                let thumb = (height * (height / (height + max))).max(px(24.));
                let travel = height - thumb;
                if travel <= px(0.) {
                    return;
                }
                let top = track.top() + travel * (-scroll.offset().y / max).clamp(0., 1.);
                let rect = Bounds::new(point(track.center().x - px(2.), top), size(px(4.), thumb));
                let engaged = grab.get().is_some() || track.contains(&window.mouse_position());
                let ink = color.opacity(if engaged { 0.78 } else { 0.32 });
                window.paint_quad(fill(rect, ink).corner_radii(px(2.)));
                window.set_cursor_style(CursorStyle::PointingHand, &hit);

                let seek = move |y: Pixels, window: &mut Window| {
                    let fraction = ((y - track.top()) / travel).clamp(0., 1.);
                    scroll.set_offset(point(scroll.offset().x, -max * fraction));
                    window.refresh();
                };
                let down = grab.clone();
                let jump = seek.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if !phase.capture() || event.button != MouseButton::Left {
                        return;
                    }
                    down.set(None);
                    if !hit.is_hovered(window) || !track.contains(&event.position) {
                        return;
                    }
                    let y = event.position.y;
                    let offset = if y >= top && y <= top + thumb {
                        y - top
                    } else {
                        jump(y - thumb / 2., window);
                        thumb / 2.
                    };
                    down.set(Some(offset));
                    cx.stop_propagation();
                });
                // Follow the pointer beyond the narrow gutter until release.
                let drag = grab.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase.capture()
                        && event.pressed_button == Some(MouseButton::Left)
                        && let Some(offset) = drag.get()
                    {
                        seek(event.position.y - offset, window);
                        cx.stop_propagation();
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase.capture() && event.button == MouseButton::Left && grab.take().is_some()
                    {
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
}
