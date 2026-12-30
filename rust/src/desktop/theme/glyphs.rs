//! Symbols of the window frame, drawn on an 18 point grid. One pen and snapped
//! corners keep them equally heavy and sharp at every display scale.
use super::Page;
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, lerp, vec2};

/// A little under 1.5 on purpose. egui then centers a line on a pixel at 100 %
/// and between two at 125 %: one crisp line instead of two faint ones.
const PEN: f32 = 1.45;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Glyph {
    Page(Page),
    Record,
    Stop,
    Save,
    Export,
    Open,
    Info,
    Warning,
}

impl Glyph {
    /// Paint the symbol around `center`. At a `size` of 18 one unit is one point.
    pub(super) fn paint(self, painter: &Painter, center: Pos2, size: f32, color: Color32) {
        let pen = Pen::new(painter, center, size / 18., color);
        match self {
            Self::Page(page) => page_symbol(&pen, page),
            Self::Record => {
                pen.ring((0., 0.), 6.6);
                pen.disc((0., 0.), 3.2);
            }
            Self::Stop => pen.block((-4.8, -4.8), (4.8, 4.8), 2),
            Self::Save => {
                pen.line(&[(-7., 3.), (-7., 7.), (7., 7.), (7., 3.)]);
                pen.arrow((0., -7.), (0., 3.));
            }
            Self::Export => {
                pen.line(&[(-7., 3.), (-7., 7.), (7., 7.), (7., 3.)]);
                pen.arrow((0., 3.), (0., -7.));
            }
            Self::Open => pen.outline(&[
                (-7., -6.),
                (-2., -6.),
                (0., -4.),
                (7., -4.),
                (7., 6.),
                (-7., 6.),
            ]),
            Self::Info => {
                pen.ring((0., 0.), 6.8);
                pen.disc((0., -3.), 1.);
                pen.line(&[(0., 0.), (0., 4.)]);
            }
            Self::Warning => {
                pen.outline(&[(0., -7.), (7., 6.), (-7., 6.)]);
                pen.line(&[(0., -2.), (0., 2.)]);
                pen.disc((0., 4.), 1.);
            }
        }
    }
}

fn page_symbol(pen: &Pen<'_>, page: Page) {
    match page {
        // A stack of records, the current one in front.
        Page::Library => {
            pen.line(&[(-4., -7.), (4., -7.)]);
            pen.line(&[(-6., -4.), (6., -4.)]);
            pen.frame((-7., -1.), (7., 7.), 2);
        }
        // Viewfinder corners around a record light.
        Page::Capture => {
            for (x, y) in [(-7., -7.), (7., -7.), (7., 7.), (-7., 7.)] {
                pen.line(&[(x, y * 3. / 7.), (x, y), (x * 3. / 7., y)]);
            }
            pen.disc((0., 0.), 3.1);
        }
        // Frame times with one late frame.
        Page::Analysis => {
            pen.line(&[(-7., -7.), (-7., 7.), (7., 7.)]);
            pen.trace(&[
                (-4., 3.),
                (-1.8, 0.6),
                (0.2, 3.),
                (2.6, -5.6),
                (4.8, 1.6),
                (7., -0.4),
            ]);
        }
        // Reference and candidate.
        Page::Compare => {
            pen.frame((-6., -1.), (-2., 7.), 1);
            pen.block((1.3, -7.7), (6.7, 7.7), 1);
        }
        Page::Sensors => {
            pen.arc((0., 2.), 7.2, 150., 390.);
            pen.trace(&[(0., 2.), (2.9, -2.1)]);
            pen.disc((0., 2.), 1.8);
        }
        // Readings in the corner of a display.
        Page::Overlay => {
            pen.frame((-7., -6.), (7., 4.), 2);
            pen.line(&[(-3., 7.), (3., 7.)]);
            pen.block((-4.6, -3.6), (0.6, 0.), 1);
        }
        // A metronome: the page is about an even beat.
        Page::Pacer => {
            pen.outline(&[(-3., -7.), (3., -7.), (6., 7.), (-6., 7.)]);
            pen.line(&[(-5., 3.), (5., 3.)]);
            pen.trace(&[(0., 3.), (5.6, -5.6)]);
        }
        Page::Exchange => {
            pen.arrow((-7., -4.), (7., -4.));
            pen.arrow((7., 4.), (-7., 4.));
        }
        Page::Settings => {
            for (y, knob) in [(-4., 3.), (4., -3.)] {
                pen.line(&[(-7., y), (knob - 2.6, y)]);
                pen.line(&[(knob + 2.6, y), (7., y)]);
                pen.ring((knob, y), 2.6);
            }
        }
    }
}

/// Units from the center of a symbol, x to the right and y down.
type Point = (f32, f32);

struct Pen<'a> {
    painter: &'a Painter,
    center: Pos2,
    unit: f32,
    stroke: Stroke,
}

impl<'a> Pen<'a> {
    fn new(painter: &'a Painter, center: Pos2, unit: f32, color: Color32) -> Self {
        let mut pen = Self {
            painter,
            center,
            unit,
            stroke: Stroke::new(PEN * unit, color),
        };
        pen.center = pen.snap(center);
        pen
    }

    fn at(&self, (x, y): Point) -> Pos2 {
        self.center + vec2(x, y) * self.unit
    }

    /// Where egui itself would put the center of a straight line of this width.
    fn snap(&self, mut at: Pos2) -> Pos2 {
        let scale = self.painter.pixels_per_point();
        self.stroke.round_center_to_pixel(scale, &mut at.x);
        self.stroke.round_center_to_pixel(scale, &mut at.y);
        at
    }

    /// Straight edges along the grid.
    fn line(&self, points: &[Point]) {
        let points = points.iter().map(|&p| self.snap(self.at(p))).collect();
        self.painter.line(points, self.stroke);
    }

    /// Like [`Self::line`], but closed.
    fn outline(&self, points: &[Point]) {
        let points = points.iter().map(|&p| self.snap(self.at(p))).collect();
        self.painter.add(Shape::closed_line(points, self.stroke));
    }

    /// Slanted edges. Snapping would bend them.
    fn trace(&self, points: &[Point]) {
        let points = points.iter().map(|&p| self.at(p)).collect();
        self.painter.line(points, self.stroke);
    }

    /// A shaft along the grid with an even head on its snapped end.
    fn arrow(&self, from: Point, to: Point) {
        let (tail, tip) = (self.snap(self.at(from)), self.snap(self.at(to)));
        let along = (tip - tail).normalized() * 3.4 * self.unit;
        let across = along.rot90();
        self.painter.line(vec![tail, tip], self.stroke);
        self.painter.line(
            vec![tip - along + across, tip, tip - along - across],
            self.stroke,
        );
    }

    /// Degrees run clockwise from three o'clock.
    fn arc(&self, (x, y): Point, radius: f32, from: f32, to: f32) {
        let points = (0..=28)
            .map(|step| {
                let angle = lerp(from..=to, step as f32 / 28.).to_radians();
                self.at((x + radius * angle.cos(), y + radius * angle.sin()))
            })
            .collect();
        self.painter.line(points, self.stroke);
    }

    fn frame(&self, from: Point, to: Point, radius: u8) {
        let rect = Rect::from_min_max(self.at(from), self.at(to));
        self.painter
            .rect_stroke(rect, radius, self.stroke, StrokeKind::Middle);
    }

    fn block(&self, from: Point, to: Point, radius: u8) {
        let rect = Rect::from_min_max(self.at(from), self.at(to));
        self.painter.rect_filled(rect, radius, self.stroke.color);
    }

    fn ring(&self, at: Point, radius: f32) {
        self.painter
            .circle_stroke(self.snap(self.at(at)), radius * self.unit, self.stroke);
    }

    fn disc(&self, at: Point, radius: f32) {
        self.painter.circle_filled(
            self.snap(self.at(at)),
            radius * self.unit,
            self.stroke.color,
        );
    }
}
