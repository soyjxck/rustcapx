// Adapted from RustBurner. Copyright (c) 2026 Afterglow contributors.
// Distributed under the MIT license in rust/notices/RustBurner-MIT.txt.
use super::{Change, Desktop, change, colors, px, ring};
use gpui::{
    AccessibleAction, App, Bounds, ElementId, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels,
    Role, SharedString, Window, canvas, div, fill, point, prelude::*, size,
};

pub(crate) fn slider(
    id: impl Into<ElementId>,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    cx: &mut Context<Desktop>,
    on_change: impl Fn(&mut Desktop, f64) + 'static,
) -> Slider {
    Slider {
        id: id.into(),
        name: None,
        range: Scale { min, max, step },
        keys: step,
        value,
        publish: change(cx, on_change),
    }
}

// Use the same inset in hit testing and drawing so the ends are reachable.
const THUMB_RADIUS: f32 = 11.;

#[derive(Clone, Copy)]
struct Scale {
    min: f64,
    max: f64,
    step: f64,
}

impl Scale {
    fn enabled(self) -> bool {
        (self.max - self.min).is_finite()
            && self.max > self.min
            && self.step.is_finite()
            && self.step > 0.
    }

    fn snap(self, value: f64) -> f64 {
        // The final frame can lie between two ticks. Keep it reachable via
        // both a drag to the right edge and the End key.
        if value >= self.max {
            return self.max;
        }
        let ticks = ((value - self.min) / self.step).round();
        (self.min + ticks * self.step).clamp(self.min, self.max)
    }

    fn fraction(self, value: f64) -> f32 {
        ((value - self.min) / (self.max - self.min)).clamp(0., 1.) as f32
    }

    fn at(self, x: Pixels, bounds: Bounds<Pixels>) -> Option<f64> {
        let width = bounds.size.width - px(2. * THUMB_RADIUS);
        if width <= px(0.) {
            return None;
        }
        let t = ((x - bounds.left() - px(THUMB_RADIUS)) / width).clamp(0., 1.);
        Some(if t >= 1. {
            self.max
        } else {
            self.snap(self.min + f64::from(t) * (self.max - self.min))
        })
    }

    #[cfg(test)]
    fn key(self, value: f64, key: &str) -> Option<f64> {
        self.key_by(value, key, self.step)
    }

    fn key_by(self, value: f64, key: &str, step: f64) -> Option<f64> {
        let next = match key {
            "home" => self.min,
            "end" => self.max,
            "left" | "down" => value - step,
            "right" | "up" => value + step,
            "pageup" => value + 10. * step,
            "pagedown" => value - 10. * step,
            _ => return None,
        };
        Some(self.snap(next))
    }
}

#[derive(IntoElement)]
pub(crate) struct Slider {
    id: ElementId,
    name: Option<SharedString>,
    value: f64,
    range: Scale,
    keys: f64,
    publish: Change<f64>,
}

impl Slider {
    /// The caption beside it, for screen readers.
    pub(crate) fn named(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// How far an arrow key and a screen reader move it, for a grid that is finer than that.
    pub(crate) fn key_step(mut self, keys: f64) -> Self {
        self.keys = keys;
        self
    }
}

struct Track {
    bounds: Bounds<Pixels>,
    dragging: bool,
    focus: gpui::FocusHandle,
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = colors(cx);
        let range = self.range;
        let keys = self.keys;
        let value = self.value;
        let id = self.id.to_string();
        let name = self.name.unwrap_or_else(|| id.replace('-', " ").into());
        if !range.enabled() || !value.is_finite() {
            return div()
                .id(self.id)
                .role(Role::Slider)
                .aria_label(name)
                .aria_disabled(true)
                .flex_1()
                .h(px(5.))
                .rounded_full()
                .bg(p.border)
                .into_any_element();
        }
        let track = window.use_keyed_state(self.id.clone(), cx, |_, cx| Track {
            bounds: Bounds::default(),
            dragging: false,
            focus: cx.focus_handle().tab_stop(true),
        });
        let focus = track.read(cx).focus.clone();
        let publish = self.publish;
        let mut control = div()
            .id(self.id)
            .debug_selector(|| id.clone())
            .role(Role::Slider)
            .accessibility_id(id)
            .aria_label(name)
            .aria_numeric_value(value)
            .aria_numeric_value_step(keys)
            .aria_min_numeric_value(range.min)
            .aria_max_numeric_value(range.max)
            .flex_1()
            .min_w(px(56.))
            .h(px(30.))
            // The thumb stays clear of the focus ring.
            .px(px(3.))
            .cursor_pointer()
            .track_focus(&focus)
            .rounded(px(9.))
            .border_1()
            .focus_visible(ring(p))
            .on_key_down({
                let publish = publish.clone();
                move |ev, _, cx| {
                    if !ev.keystroke.modifiers.modified()
                        && let Some(next) = range.key_by(value, &ev.keystroke.key, keys)
                    {
                        publish(next, cx);
                        cx.stop_propagation();
                    }
                }
            })
            .on_mouse_down_out({
                let track = track.clone();
                move |_, _, cx| {
                    // Capture can be lost without a release while switching windows.
                    if track.read(cx).dragging {
                        track.update(cx, |state, _| state.dragging = false);
                    }
                }
            })
            .on_mouse_down(MouseButton::Left, {
                let publish = publish.clone();
                let track = track.clone();
                move |ev, window, cx| {
                    focus.focus(window, cx);
                    let bounds = track.update(cx, |state, _| {
                        state.dragging = true;
                        state.bounds
                    });
                    if let Some(next) = range.at(ev.position.x, bounds) {
                        publish(next, cx);
                    }
                    cx.stop_propagation();
                }
            });
        for (action, key) in [
            (AccessibleAction::Increment, "up"),
            (AccessibleAction::Decrement, "down"),
        ] {
            let publish = publish.clone();
            control = control.on_a11y_action(action, move |_, _, cx| {
                if let Some(next) = range.key_by(value, key, keys) {
                    publish(next, cx);
                }
            });
        }
        let control = control.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    track.update(cx, |state, _| state.bounds = bounds);
                    let y = bounds.center().y;
                    let radius = px(THUMB_RADIUS);
                    let width = (bounds.size.width - radius * 2.).max(px(0.));
                    let left = bounds.left() + radius;
                    let progress = width * range.fraction(value);
                    let bar = |w, color| {
                        fill(Bounds::new(point(left, y - px(3.)), size(w, px(6.))), color)
                            .corner_radii(px(3.))
                    };
                    window.paint_quad(bar(width, p.border));
                    if progress > px(0.) {
                        window.paint_quad(bar(progress, p.accent));
                    }
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(left + progress - radius, y - radius),
                                size(radius * 2., radius * 2.),
                            ),
                            p.tile,
                        )
                        .corner_radii(radius)
                        .border_widths(px(3.))
                        .border_color(p.accent),
                    );

                    // A captured Windows drag must finish even when the pointer leaves the track.
                    let drag = track.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        if phase.bubble()
                            && ev.dragging()
                            && drag.read(cx).dragging
                            && drag.read(cx).focus.is_focused(window)
                            && let Some(next) = range.at(ev.position.x, bounds)
                        {
                            publish(next, cx);
                        }
                    });
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                        if phase.capture()
                            && ev.button == MouseButton::Left
                            && track.read(cx).dragging
                        {
                            track.update(cx, |state, _| state.dragging = false);
                        }
                    });
                },
            )
            .size_full(),
        );
        control
            .children(crate::desktop::ui::focus::mark(cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partial_step_at_the_end_of_a_replay_remains_reachable() {
        let range = Scale {
            min: 0.,
            max: 2.003,
            step: 0.01,
        };
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(160.), px(28.)));
        assert_eq!(range.at(px(160.), bounds), Some(2.003));
        assert_eq!(range.key(0., "end"), Some(2.003));
        assert_eq!(range.key(2.003, "home"), Some(0.));
    }

    #[test]
    fn a_fine_replay_grid_does_not_turn_arrow_keys_into_sub_frame_steps() {
        let range = Scale {
            min: 0.,
            max: 2.003,
            step: 0.001,
        };
        assert!((range.key_by(0.005, "right", 0.1).unwrap() - 0.105).abs() < 1e-9);
        assert_eq!(range.key_by(2., "right", 0.1), Some(2.003));
        assert_eq!(range.key_by(0.005, "left", 0.1), Some(0.));
    }

    #[test]
    fn drag_matches_keyboard_steps_and_clamps_to_limits() {
        let s = Scale {
            min: -25.,
            max: 25.,
            step: 5.,
        };
        let bounds = Bounds::new(point(px(12.), px(5.)), size(px(116.), px(28.)));
        for (x, value) in [
            (0., -25.),
            (20., -25.),
            (30., -20.),
            (70., 0.),
            (78., 5.),
            (150., 25.),
        ] {
            assert_eq!(s.at(px(x), bounds), Some(value));
        }
        assert_eq!(s.key(-25., "right"), Some(-20.));
        assert_eq!(s.key(25., "up"), Some(25.));
        assert_eq!(s.key(5., "pagedown"), Some(-25.));
        assert_eq!(s.key(5., "enter"), None);
        assert_eq!(s.at(px(0.), Bounds::default()), None);
        assert!(
            !Scale {
                min: 1.,
                max: 1.,
                step: 1.
            }
            .enabled()
        );
        assert!(
            !Scale {
                min: 1.,
                max: 10.,
                step: 0.
            }
            .enabled()
        );
    }
}
