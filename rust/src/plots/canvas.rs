use super::scale::{self, Axis, Sample};
use crate::desktop::ui::Palette;
use gpui::{
    AnyElement, App, Bounds, Context, Div, Hsla, MouseButton, MouseUpEvent, PathBuilder, Pixels,
    Point, TextAlign, Window, div, fill, point, prelude::*, px, size,
};
use std::{cell::Cell, rc::Rc};

/// The height of the window that the heights of the charts are made for, the one it opens with.
const USUAL_WINDOW: f32 = 852.;

/// A chart of a page. A large window makes it higher and a small one lower, so that it does not
/// become a strip across a wide screen or push everything else out of a low one.
#[derive(IntoElement)]
pub(crate) struct Fitted {
    height: f32,
    chart: AnyElement,
}

impl Fitted {
    /// `chart` fills the room it gets, which has this height in a window of the usual size.
    pub fn new(height: f32, chart: impl IntoElement) -> Self {
        Self {
            height,
            chart: chart.into_any_element(),
        }
    }
}

impl RenderOnce for Fitted {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let height = fitted(self.height, window.viewport_size().height.into());
        div().w_full().h(px(height)).flex_none().child(self.chart)
    }
}

fn fitted(height: f32, window: f32) -> f32 {
    (height * (window / USUAL_WINDOW).clamp(0.75, 2.5)).round()
}

#[derive(Clone, Copy)]
pub(crate) struct Chart {
    pub rect: Bounds<Pixels>,
    pub x: Axis,
    pub y: Axis,
}

impl Chart {
    pub fn new(bounds: Bounds<Pixels>, x: Sample, y: Sample) -> Option<Self> {
        if bounds.size.width < px(135.) || bounds.size.height < px(56.) {
            return None;
        }
        let rect = Bounds::from_corners(
            bounds.origin + point(px(68.), px(12.)),
            bounds.bottom_right() - point(px(34.), px(26.)),
        );
        Some(Self {
            x: Axis::new(x, rect.left().into(), rect.right().into()),
            y: Axis::new(y, rect.bottom().into(), rect.top().into()),
            rect,
        })
    }
    pub fn at(self, x: f64, y: f64) -> Point<Pixels> {
        point(px(self.x.position(x)), px(self.y.position(y)))
    }
    pub fn grid(self, unit: &str, p: Palette, w: &mut Window, cx: &mut App) {
        let step = scale::nice_step(
            self.y.max - self.y.min,
            ((f32::from(self.rect.size.height) / 32.) as usize).max(2),
        );
        for value in scale::ticks((self.y.min, self.y.max), step) {
            let pt = self.at(self.x.min, value);
            w.paint_quad(fill(
                Bounds::new(pt, size(self.rect.size.width, px(1.))),
                p.border,
            ));
            let text = scale::quantity(value, scale::decimals(step), unit);
            let line = shape(text, p.muted, w);
            let _ = line.paint(
                pt - point(line.width + px(7.), px(9.)),
                px(18.),
                TextAlign::Left,
                None,
                w,
                cx,
            );
        }
    }
    pub fn ticks(self, times: bool, p: Palette, w: &mut Window, cx: &mut App) {
        let step = if times {
            scale::time_step
        } else {
            scale::nice_step
        };
        let step = step(
            self.x.max - self.x.min,
            ((f32::from(self.rect.size.width) / 100.) as usize).max(1),
        );
        let decimals = scale::decimals(step);
        for x in scale::ticks((self.x.min, self.x.max), step) {
            let text = if times {
                scale::time_text(x, scale::uses_clock(self.x.max), decimals)
            } else {
                scale::quantity(x, decimals, "ms")
            };
            self.tick(x, text, p, w, cx);
        }
    }
    pub fn tick(self, x: f64, text: String, p: Palette, w: &mut Window, cx: &mut App) {
        let top = self.at(x, self.y.max);
        w.paint_quad(fill(
            Bounds::new(top, size(px(1.), self.rect.size.height)),
            p.border.opacity(0.4),
        ));
        let line = shape(text, p.muted, w);
        let pos = self.at(x, self.y.min) + point(-line.width * 0.5, px(5.));
        let _ = line.paint(pos, px(18.), TextAlign::Left, None, w, cx);
    }
    pub fn highlight(self, (a, b): Sample, color: Hsla, w: &mut Window) {
        let x0 = a.min(b).max(self.x.min);
        let x1 = a.max(b).min(self.x.max);
        if x1 > x0 {
            let bounds = Bounds::from_corners(self.at(x0, self.y.max), self.at(x1, self.y.min));
            w.paint_quad(
                fill(bounds, color.opacity(0.14))
                    .border_widths(px(1.))
                    .border_color(color.opacity(0.72)),
            );
        }
    }
}

fn shape(text: String, color: Hsla, w: &Window) -> gpui::ShapedLine {
    // Track names and units can originate in CSV cells containing line breaks.
    let text = if text.contains(['\r', '\n']) {
        text.replace(['\r', '\n'], " ")
    } else {
        text
    };
    let mut run = w.text_style().to_run(text.len());
    run.color = color;
    w.text_system()
        .shape_line(text.into(), px(11.5), &[run], None)
}

pub(crate) fn bubble(
    rect: Bounds<Pixels>,
    at: Point<Pixels>,
    text: String,
    p: Palette,
    w: &mut Window,
    cx: &mut App,
) {
    let line = shape(text, p.text, w);
    let width = line.width + px(18.);
    let x = (at.x - width * 0.5)
        .min(rect.right() - width)
        .max(rect.left());
    let y = if at.y > rect.top() + px(34.) {
        at.y - px(33.)
    } else {
        at.y + px(6.)
    };
    let b = Bounds::new(point(x, y), size(width, px(26.)));
    w.paint_quad(
        fill(b, p.panel)
            .corner_radii(px(5.))
            .border_widths(px(1.))
            .border_color(p.border),
    );
    let _ = line.paint(
        b.origin + point(px(9.), px(4.)),
        px(18.),
        TextAlign::Left,
        None,
        w,
        cx,
    );
}

pub(crate) fn trace(points: &[Point<Pixels>], color: Hsla, w: &mut Window) {
    let Some((&first, rest)) = points.split_first() else {
        return;
    };
    if rest.is_empty() {
        w.paint_quad(
            fill(
                Bounds::new(first - point(px(2.), px(2.)), size(px(4.), px(4.))),
                color,
            )
            .corner_radii(px(2.)),
        );
        return;
    }
    let mut line = PathBuilder::stroke(px(1.65));
    line.move_to(first);
    for &at in rest {
        line.line_to(at);
    }
    if let Ok(path) = line.build() {
        w.paint_path(path, color);
    }
}

#[derive(Default, Clone)]
pub(crate) struct Gesture {
    axis: Rc<Cell<Option<Chart>>>,
    start: Rc<Cell<Option<f32>>>,
}
impl Gesture {
    pub fn clear(&self) {
        self.axis.set(None);
        self.start.set(None);
    }

    pub fn selection(&self, end: Pixels) -> Option<Sample> {
        selected(self.axis.get()?.x, self.start.get()?, end.into())
    }

    pub fn chart(&self) -> Option<Chart> {
        self.axis.get()
    }

    pub fn paint(&self, chart: Chart, w: &mut Window, color: Hsla) {
        self.axis.set(Some(chart));
        if let Some(x) = self.start.get() {
            chart.highlight(
                (chart.x.value(x), chart.x.value(w.mouse_position().x.into())),
                color,
                w,
            );
        }
    }
}

fn selected(axis: Axis, a: f32, b: f32) -> Option<Sample> {
    let left = axis.value(a.min(b));
    let right = axis.value(a.max(b));
    (right > left && (axis.position(right) - axis.position(left)).abs() >= 3.)
        .then_some((left, right))
}

/// Do not update metrics while dragging a range. Commit once, even if the
/// mouse was released outside the plotting area.
pub(crate) fn brush<T: 'static>(
    id: &'static str,
    g: &Gesture,
    cx: &mut Context<T>,
    apply: impl Fn(&mut T, Option<Sample>) + Copy + 'static,
) -> gpui::Stateful<Div> {
    let start = g.clone();
    let finish = || {
        let g = g.clone();
        move |state: &mut T, event: &MouseUpEvent, w: &mut Window, cx: &mut Context<T>| {
            if let (Some(from), Some(chart)) = (g.start.take(), g.axis.get()) {
                if let Some(range) = selected(chart.x, from, event.position.x.into()) {
                    apply(state, Some(range));
                    cx.notify();
                }
                w.refresh();
            }
        }
    };
    let escape = g.clone();
    div()
        .flex_none()
        .id(id)
        .debug_selector(move || id.into())
        .focusable()
        .w_full()
        .cursor(gpui::CursorStyle::Crosshair)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |state, event: &gpui::MouseDownEvent, w, cx| {
                if start
                    .axis
                    .get()
                    .is_some_and(|c| c.rect.contains(&event.position))
                {
                    if event.click_count >= 2 {
                        start.start.set(None);
                        apply(state, None);
                        cx.notify();
                    } else {
                        start.start.set(Some(event.position.x.into()));
                    }
                    w.refresh();
                }
            }),
        )
        .on_key_down(move |e, w, _| {
            if e.keystroke.key == "escape" {
                escape.start.set(None);
                w.refresh();
            }
        })
        .on_mouse_move(|_, w, _| w.refresh())
        .on_hover(|_, w, _| w.refresh())
        .on_mouse_up(MouseButton::Left, cx.listener(finish()))
        .on_mouse_up_out(MouseButton::Left, cx.listener(finish()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_in_either_direction_selects_seconds_clamped_to_plot() {
        let axis = Axis::new((0., 60.), 40., 160.);
        assert_eq!(selected(axis, 50., 80.), Some((5., 20.)));
        assert_eq!(selected(axis, 80., 50.), Some((5., 20.)));
        assert_eq!(selected(axis, 180., 10.), Some((0., 60.)));
        assert_eq!(selected(axis, 60., 60.), None);
        assert_eq!(selected(axis, 60., 61.), None);
    }

    #[test]
    fn a_chart_keeps_its_share_of_the_window_within_limits() {
        // The heights of an unscaled 4K, 1440p and 1080p screen, the usual window and the lowest.
        let heights = [2160., 1340., 1080., 852., 640., 440.].map(|window| fitted(235., window));
        assert_eq!(heights, [588., 370., 298., 235., 177., 176.]);
    }
}
