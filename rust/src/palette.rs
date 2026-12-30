//! Desktop colors are local to the view being painted. A HUD can use an
//! independent context and retains its own colors when the desktop changes.
use egui::{Color32, Context, Painter, Ui};

pub(crate) struct Palette {
    pub(crate) base: Color32,
    pub(crate) pool: Color32,
    pub(crate) panel: Color32,
    pub(crate) above: Color32,
    pub(crate) border: Color32,
    pub(crate) text: Color32,
    pub(crate) muted: Color32,
    pub(crate) faint: Color32,
    pub(crate) hover: Color32,
    pub(crate) pressed: Color32,
    pub(crate) deep: Color32,
    pub(crate) on_chosen: Color32,
    pub(crate) chosen_hover: Color32,
    pub(crate) edge: Color32,
    pub(crate) good: Color32,
    pub(crate) gold: Color32,
    pub(crate) red: Color32,
    pub(crate) chosen: Color32,
    pub(crate) axis: Color32,
    pub(crate) stripe: Color32,
    pub(crate) trace: Color32,
    pub(crate) alternate: Color32,
    pub(crate) neutral: Color32,
}

pub(crate) const DARK: Palette = Palette {
    base: Color32::from_rgb(0x0b, 0x0c, 0x0e),
    pool: Color32::from_rgb(0x2b, 0x2e, 0x34),
    panel: Color32::from_rgb(0x17, 0x19, 0x1c),
    above: Color32::from_rgb(0x24, 0x27, 0x2c),
    border: Color32::from_rgb(0x2a, 0x2d, 0x32),
    text: Color32::from_rgb(0xff, 0xff, 0xff),
    muted: Color32::from_rgb(0xb6, 0xba, 0xbf),
    faint: Color32::from_rgb(0x96, 0x9b, 0xa2),
    hover: Color32::from_rgb(0x2f, 0x33, 0x39),
    pressed: Color32::from_rgb(0x1f, 0x22, 0x26),
    deep: Color32::from_rgb(0x0f, 0x11, 0x13),
    on_chosen: Color32::from_rgb(0x10, 0x11, 0x14),
    chosen_hover: Color32::from_rgb(0xe6, 0xe7, 0xe9),
    edge: Color32::from_rgb(0x3b, 0x3f, 0x46),
    good: Color32::from_rgb(0x7b, 0xe0, 0xa2),
    gold: Color32::from_rgb(0xff, 0xc2, 0x53),
    red: Color32::from_rgb(0xff, 0x7f, 0x72),
    chosen: Color32::from_rgb(0x33, 0x37, 0x3d),
    axis: Color32::from_rgb(0x49, 0x4e, 0x55),
    stripe: Color32::from_rgb(0x1d, 0x1f, 0x23),
    trace: Color32::from_rgb(0xff, 0xff, 0xff),
    alternate: Color32::from_rgb(0x96, 0x9b, 0xa2),
    neutral: Color32::from_rgb(0xb6, 0xba, 0xbf),
};

pub(crate) const LIGHT: Palette = Palette {
    base: Color32::from_rgb(0xdc, 0xde, 0xe1),
    pool: Color32::from_rgb(0xf6, 0xf8, 0xfb),
    panel: Color32::from_rgb(0xff, 0xff, 0xff),
    above: Color32::from_rgb(0xec, 0xee, 0xf0),
    border: Color32::from_rgb(0xe1, 0xe3, 0xe6),
    text: Color32::from_rgb(0x10, 0x11, 0x14),
    muted: Color32::from_rgb(0x4a, 0x4e, 0x54),
    faint: Color32::from_rgb(0x5c, 0x61, 0x67),
    hover: Color32::from_rgb(0xe1, 0xe4, 0xe7),
    pressed: Color32::from_rgb(0xd8, 0xdb, 0xdf),
    deep: Color32::from_rgb(0xf4, 0xf5, 0xf6),
    on_chosen: Color32::from_rgb(0xff, 0xff, 0xff),
    chosen_hover: Color32::from_rgb(0x2a, 0x2c, 0x31),
    edge: Color32::from_rgb(0xd3, 0xd6, 0xda),
    good: Color32::from_rgb(0x08, 0x65, 0x39),
    gold: Color32::from_rgb(0x80, 0x4c, 0x00),
    red: Color32::from_rgb(0xa5, 0x22, 0x18),
    chosen: Color32::from_rgb(0xc9, 0xd0, 0xd9),
    axis: Color32::from_rgb(0xa4, 0xa9, 0xaf),
    stripe: Color32::from_rgb(0xf3, 0xf4, 0xf5),
    trace: Color32::from_rgb(0x10, 0x11, 0x14),
    alternate: Color32::from_rgb(0x60, 0x65, 0x6c),
    neutral: Color32::from_rgb(0x4a, 0x4e, 0x54),
};

pub(crate) fn palette(dark: bool) -> &'static Palette {
    if dark { &DARK } else { &LIGHT }
}

pub(crate) fn colors(ui: &Ui) -> &'static Palette {
    palette(ui.visuals().dark_mode)
}

pub(crate) fn for_context(ctx: &Context) -> &'static Palette {
    palette(ctx.style().visuals.dark_mode)
}

pub(crate) fn for_painter(painter: &Painter) -> &'static Palette {
    for_context(painter.ctx())
}

pub(crate) fn badge_fill(ink: Color32) -> Color32 {
    ink.gamma_multiply(0.095)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color32, b: Color32) -> f32 {
        let luminance = |color| {
            let c = egui::Rgba::from(color);
            0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn control_text_and_chart_series_are_readable_in_both_modes() {
        for p in [&DARK, &LIGHT] {
            for bg in [p.panel, p.deep, p.above, p.base, p.pool] {
                for ink in [p.text, p.muted, p.faint] {
                    assert!(contrast(ink, bg) >= 4.5);
                }
                for ink in [p.good, p.gold, p.red] {
                    let tinted = bg.blend(badge_fill(ink));
                    assert!(contrast(ink, tinted) >= 4.5, "{ink:?} on {tinted:?}");
                }
            }
            for chosen in [p.text, p.chosen_hover, p.muted] {
                assert!(contrast(p.on_chosen, chosen) >= 4.5);
            }
            assert!(contrast(p.trace, p.alternate) >= 2.5);
            assert!(contrast(p.alternate, p.panel) >= 3.);
        }
    }
}
