// Adapted from RustBurner. Copyright (c) 2026 Afterglow contributors.
// Distributed under the MIT license in rust/notices/RustBurner-MIT.txt.
//! The small map uses logical monitor pixels. The OLED orbit operates in physical pixels.
use super::{Desktop, percent, slider};
use crate::desktop::ui::*;
use crate::overlay::{
    Layout,
    layout::{Anchor, OFFSET, SCALE},
    monitors::Monitors,
    orbit::{INTERVAL_S, RADIUS_PX},
};
use emath::{Pos2, Rect, Vec2, pos2, vec2};
use gpui::{
    Bounds, Context, Div, HitboxBehavior, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, canvas, div, fill, point, prelude::*, size,
};
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
pub(super) struct Position {
    open: bool,
    grab: Rc<Cell<Option<Vec2>>>,
}

impl Position {
    pub(super) fn controls(
        &self,
        lang: crate::desktop::language::Language,
        layout: &Layout,
        cx: &mut Context<Desktop>,
    ) -> Div {
        let p = colors(cx);
        let selected = layout.monitor.as_ref();
        let monitors = if self.open {
            Monitors::look()
        } else {
            Monitors::known()
        };
        let name = selected.map_or(lang.text("Main monitor"), |choice| &choice.name);
        let mut settings = col().child(heading(lang.text("Position"), p)).child(
            button("layout-monitor", name, self.open, true, cx, |app| {
                let state = &mut app.designs.editor.position;
                state.open = !state.open;
            })
            .aria_expanded(self.open)
            .justify_between()
            .truncate()
            .child(icon("\u{e70d}", 10., p.muted)),
        );
        if self.open {
            settings = settings.child(button(
                "layout-main",
                lang.text("Main monitor"),
                selected.is_none(),
                true,
                cx,
                |app| {
                    app.edit_layout().monitor = None;
                    app.designs.editor.position.open = false;
                },
            ));
            let chosen = selected.and_then(|c| monitors.find(c));
            for (i, (line, monitor)) in monitors.lines().into_iter().enumerate() {
                let choice = monitor.choice();
                settings = settings.child(
                    button(
                        ("layout-screen", i),
                        line,
                        Some(monitor) == chosen,
                        true,
                        cx,
                        move |app| {
                            app.edit_layout().monitor = Some(choice.clone());
                            app.designs.editor.position.open = false;
                        },
                    )
                    .truncate(),
                );
            }
        }
        if let Some(choice) = selected.filter(|choice| monitors.lacks(choice)) {
            settings = settings.child(label(
                format!(
                    "{} is not connected. The HUD stays on the main monitor until it returns.",
                    choice.name
                ),
                13.,
                p.gold,
            ));
        }
        for anchors in Anchor::ALL.chunks(3) {
            let mut line = row().w_full().gap(px(5.));
            for &anchor in anchors {
                line = line.child(
                    button(
                        ("layout-anchor", anchor as usize),
                        anchor.name(),
                        layout.anchor == anchor,
                        true,
                        cx,
                        move |app| app.edit_layout().hang_at(anchor),
                    )
                    .flex_1()
                    .min_w(px(0.))
                    .px(px(3.))
                    .text_size(px(12.5)),
                );
            }
            settings = settings.child(line);
        }
        let left = if layout.anchor.is_centered() {
            -OFFSET
        } else {
            0.
        };
        settings = settings
            .child(slider(
                "hud-x",
                lang.text("X offset"),
                layout.offset[0],
                (left..=OFFSET, 1., "px"),
                cx,
                |app, n| app.edit_layout().offset[0] = n,
            ))
            .child(slider(
                "hud-y",
                lang.text("Y offset"),
                layout.offset[1],
                (0.0..=OFFSET, 1., "px"),
                cx,
                |app, n| app.edit_layout().offset[1] = n,
            ))
            .child(slider(
                "hud-scale",
                lang.text("Scale"),
                layout.scale * 100.,
                (percent(SCALE), 1., "%"),
                cx,
                |app, n| app.edit_layout().scale = n / 100.,
            ))
            .child(row().child(toggle(
                "hud-orbit",
                lang.text("OLED pixel orbit"),
                layout.pixel_orbit.enabled,
                true,
                cx,
                |app, on| app.edit_layout().pixel_orbit.enabled = on,
            )));
        if layout.pixel_orbit.enabled {
            settings = settings
                .child(label(
                    "Move one pixel per interval within the chosen range to reduce OLED burn-in.",
                    13.,
                    p.muted,
                ))
                .child(slider(
                    "orbit-interval",
                    lang.text("Interval"),
                    layout.pixel_orbit.interval_s as f32,
                    (
                        *INTERVAL_S.start() as f32..=*INTERVAL_S.end() as f32,
                        1.,
                        "s",
                    ),
                    cx,
                    |app, n| app.edit_layout().pixel_orbit.interval_s = n as u32,
                ))
                .child(slider(
                    "orbit-radius",
                    lang.text("Range"),
                    layout.pixel_orbit.radius_px as f32,
                    (
                        *RADIUS_PX.start() as f32..=*RADIUS_PX.end() as f32,
                        1.,
                        "px",
                    ),
                    cx,
                    |app, n| app.edit_layout().pixel_orbit.radius_px = n as u32,
                ));
        }
        settings
    }

    pub(super) fn map(
        &self,
        lang: crate::desktop::language::Language,
        layout: &Layout,
        extent: Vec2,
        cx: &mut Context<Desktop>,
    ) -> Div {
        let p = colors(cx);
        let monitors = Monitors::known();
        let monitor = monitors.home(layout.monitor.as_ref());
        let screen = monitor.map_or(vec2(1920., 1080.), |m| m.stage.extent() / m.stage.scale);
        let title = monitor.map_or(lang.text("Main monitor"), |m| &m.name);
        let hud = if extent == Vec2::ZERO {
            vec2(120., 40.)
        } else {
            extent
        };
        let anchor = layout.anchor;
        let offset = layout.offset.into();
        let owner = cx.weak_entity();
        let grab = self.grab.clone();
        let diagram = canvas(
            move |bounds, window, _| {
                let area = Rect::from_min_size(
                    at(bounds.origin),
                    vec2(f32::from(bounds.size.width), f32::from(bounds.size.height)),
                );
                let map = Map::new(area, screen, hud, anchor, offset);
                let hit = window.insert_hitbox(pixels(map.frame), HitboxBehavior::Normal);
                (map, hit)
            },
            move |_, (map, hit), window, _| {
                window.paint_quad(
                    fill(pixels(map.frame), p.bg)
                        .corner_radii(px(7.))
                        .border_widths(px(1.))
                        .border_color(p.border),
                );
                for point in Anchor::ALL {
                    let center = map.frame.shrink(8.).lerp_inside(point.factor());
                    let dot = Rect::from_center_size(center, Vec2::splat(5.));
                    let color = if anchor == point {
                        p.accent
                    } else {
                        p.muted.opacity(0.5)
                    };
                    window.paint_quad(fill(pixels(dot), color).corner_radii(px(3.)));
                }
                window.paint_quad(
                    fill(pixels(map.block), p.blue.opacity(0.38))
                        .corner_radii(px(3.))
                        .border_widths(px(1.))
                        .border_color(p.blue),
                );
                let down = grab.clone();
                let target = owner.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase.bubble() && event.button == MouseButton::Left {
                        down.set(None);
                        if hit.is_hovered(window) {
                            let pointer = at(event.position);
                            let offset = map.grab(pointer);
                            down.set(Some(offset));
                            if !map.block.contains(pointer) {
                                let _ = target.update(cx, |app, cx| {
                                    map.place(app.edit_layout(), pointer, offset);
                                    cx.notify();
                                });
                            }
                            cx.stop_propagation();
                        }
                    }
                });
                let drag = grab.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase.bubble()
                        && event.dragging()
                        && let Some(offset) = drag.get()
                    {
                        let _ = owner.update(cx, |app, cx| {
                            map.place(app.edit_layout(), at(event.position), offset);
                            cx.notify();
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
                    if phase.capture() && event.button == MouseButton::Left {
                        grab.set(None);
                    }
                });
            },
        )
        .size_full();
        col()
            .gap(px(6.))
            .child(heading(title, p))
            .child(label(
                lang.text("Drag to position the overlay."),
                13.,
                p.muted,
            ))
            .child(
                div()
                    .w_full()
                    .h(px(166.))
                    .flex_none()
                    .cursor_grab()
                    .child(diagram),
            )
    }
}

fn at(point: Point<Pixels>) -> Pos2 {
    pos2(point.x.into(), point.y.into())
}

fn pixels(rect: Rect) -> Bounds<Pixels> {
    Bounds::new(
        point(gpui::px(rect.min.x), gpui::px(rect.min.y)),
        size(gpui::px(rect.width()), gpui::px(rect.height())),
    )
}

#[derive(Clone, Copy)]
struct Map {
    screen: Vec2,
    hud: Vec2,
    frame: Rect,
    block: Rect,
    ratio: f32,
}

impl Map {
    fn new(area: Rect, screen: Vec2, hud: Vec2, anchor: Anchor, offset: Vec2) -> Self {
        let ratio = (area.size() / screen).min_elem().max(0.001);
        let frame = Rect::from_center_size(area.center(), screen * ratio);
        let corner = anchor.place(offset, hud, screen);
        let block = Rect::from_min_size(
            frame.min + corner.to_vec2() * ratio,
            (hud * ratio).max(vec2(8., 5.)),
        )
        .intersect(frame);
        Self {
            screen,
            hud,
            frame,
            block,
            ratio,
        }
    }

    fn grab(self, pointer: Pos2) -> Vec2 {
        if self.block.contains(pointer) {
            (pointer - self.block.min) / self.ratio
        } else {
            self.hud * 0.5
        }
    }

    fn place(self, layout: &mut Layout, pointer: Pos2, grab: Vec2) {
        let corner = (pointer - self.frame.min) / self.ratio - grab;
        let (anchor, offset) = Anchor::nearest(corner.to_pos2(), self.hud, self.screen);
        layout.anchor = anchor;
        layout.offset =
            [offset.x, offset.y].map(|v| ((v / 8.).round() * 8.).clamp(-OFFSET, OFFSET) + 0.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_drag_preserves_the_grab_point_and_snaps_across_anchors() {
        let mut layout = Layout::default();
        let area = Rect::from_min_size(pos2(100., 235.), vec2(500., 200.));
        let map = Map::new(
            area,
            vec2(1600., 800.),
            vec2(200., 120.),
            layout.anchor,
            layout.offset.into(),
        );
        let pressed = map.block.min + vec2(6., 3.);
        let grab = map.grab(pressed);
        map.place(&mut layout, pressed, grab);
        assert_eq!(layout.offset, [16., 16.]);
        map.place(&mut layout, pressed + vec2(342., 162.), grab);
        assert_eq!(layout.anchor, Anchor::BottomRight);
        assert_eq!(layout.offset, [16., 16.]);
        map.place(
            &mut layout,
            map.frame.center() - vec2(20., 0.),
            map.hud * 0.5,
        );
        assert!(layout.anchor.is_centered());
        assert_eq!(layout.offset[0], -80.);
    }
}
