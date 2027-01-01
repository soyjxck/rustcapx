//! A graphite workspace, a floating rail and high-contrast controls. Dashboard
//! edits are displayed using the original HUD fonts, colors and geometry.
mod glyphs;
mod mark;
mod typefaces;

pub(super) use typefaces::activate as activate_fonts;
use typefaces::{body, bold};

pub(super) use glyphs::Glyph;

use super::{Appearance, Page};
use egui::{
    Align, Align2, Area, Button, Color32, Context, CornerRadius, CursorIcon, FontFamily, FontId,
    Frame, Galley, IconData, Label, LayerId, Layout, Margin, Order, Painter, Rect, Response,
    RichText, Sense, Shadow, Stroke, StrokeKind, TextStyle, Ui, Visuals, Widget, WidgetInfo,
    WidgetType, pos2,
    style::{HandleShape, ScrollStyle},
    text::{LayoutJob, TextWrapping},
    vec2,
};
use std::sync::Arc;

use crate::palette::{Palette, badge_fill, for_painter, palette};
pub(super) use crate::palette::{colors, for_context};

const PILL: u8 = 17;
const ROUND: u8 = 22;

fn shadow(dark: bool) -> Shadow {
    Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 108 } else { 32 }),
    }
}

pub(super) fn setup(ctx: &Context) {
    typefaces::install(ctx);
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        configure(ctx, theme);
    }
}

fn configure(ctx: &Context, theme: egui::Theme) {
    let dark = theme == egui::Theme::Dark;
    let pal = palette(dark);
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.panel_fill = pal.base;
    v.extreme_bg_color = pal.deep;
    v.faint_bg_color = pal.stripe;
    v.window_fill = if dark { pal.above } else { pal.panel };
    v.window_stroke = Stroke::new(1.0_f32, pal.edge);
    v.window_corner_radius = CornerRadius::same(ROUND);
    v.menu_corner_radius = CornerRadius::same(14);
    v.window_shadow = shadow(dark);
    v.popup_shadow = shadow(dark);
    v.hyperlink_color = pal.text;
    v.warn_fg_color = pal.gold;
    v.error_fg_color = pal.red;
    v.selection.bg_fill = pal.chosen;
    v.selection.stroke = Stroke::new(1.5_f32, pal.text);
    v.text_cursor.stroke = Stroke::new(1.5_f32, pal.text);
    v.slider_trailing_fill = true;
    v.handle_shape = HandleShape::Circle;
    v.disabled_alpha = 0.46;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border);
    for (widget, fill, edge) in [
        (&mut v.widgets.inactive, pal.above, Color32::TRANSPARENT),
        (&mut v.widgets.hovered, pal.hover, pal.edge),
        (&mut v.widgets.active, pal.pressed, pal.text),
        (&mut v.widgets.open, pal.hover, pal.faint),
    ] {
        widget.weak_bg_fill = fill;
        widget.bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0_f32, edge);
        widget.fg_stroke = Stroke::new(1.45_f32, pal.text);
        widget.corner_radius = CornerRadius::same(PILL);
        widget.expansion = 0.0;
    }
    ctx.set_visuals_of(theme, v);
    ctx.style_mut_of(theme, |style| {
        #[cfg(debug_assertions)]
        {
            style.debug.show_unaligned = false;
        }
        style.spacing.item_spacing = vec2(6., 9.);
        style.spacing.interact_size = vec2(36., 32.);
        style.spacing.button_padding = vec2(14., 7.);
        style.spacing.icon_width = 15.;
        style.spacing.icon_width_inner = 8.;
        style.spacing.icon_spacing = 7.;
        style.spacing.slider_rail_height = 4.;
        style.spacing.combo_height = 300.;
        style.spacing.menu_margin = Margin::same(6);
        style.spacing.tooltip_width = 380.;
        // A quiet bar beside the content instead of one that appears on top of it.
        style.spacing.scroll = ScrollStyle {
            bar_width: 7.,
            bar_outer_margin: 1.,
            floating_width: 4.,
            floating_allocated_width: 8.,
            handle_min_length: 32.,
            active_background_opacity: 0.,
            interact_background_opacity: 0.4,
            dormant_handle_opacity: 0.15,
            active_handle_opacity: 0.24,
            interact_handle_opacity: 0.5,
            ..ScrollStyle::floating()
        };
        for (name, font) in [
            (TextStyle::Heading, FontId::proportional(21.)),
            (TextStyle::Body, FontId::proportional(14.)),
            (TextStyle::Button, FontId::proportional(14.)),
            (TextStyle::Small, FontId::proportional(12.)),
            (
                TextStyle::Monospace,
                FontId::new(13., FontFamily::Monospace),
            ),
        ] {
            style.text_styles.insert(name, font);
        }
    });
}

/// Keep the original text in the galley for assistive tools, even when it is elided.
fn one_line(p: &Painter, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width.max(0.));
    p.layout_job(job)
}

/// How far the baseline of the first line lies below the top of the text.
fn baseline(galley: &Galley) -> f32 {
    galley.rows.first().map_or(0., |row| {
        row.pos.y + row.glyphs.first().map_or(row.size.y, |glyph| glyph.pos.y)
    })
}

/// A title in the heavier weight. It wraps like a label.
pub(super) fn heading(ui: &mut Ui, title: &str, size: f32) -> Response {
    let pal = colors(ui);
    let text = RichText::new(title)
        .font(bold(ui.painter(), size))
        .color(pal.text)
        .extra_letter_spacing(-0.25);
    let (at, galley, response) = Label::new(text).selectable(false).layout_in_ui(ui);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, ui.is_enabled(), title));
    if ui.is_rect_visible(response.rect) {
        ui.painter().galley(at, galley, pal.text);
    }
    response
}

pub(super) fn panel(ui: &Ui) -> Frame {
    let frame = panel_frame(colors(ui));
    if ui.ctx().content_rect().width() < 1080. || ui.ctx().content_rect().height() < 700. {
        frame
            .inner_margin(Margin::symmetric(16, 14))
            .corner_radius(18)
    } else {
        frame
    }
}
pub(super) fn panel_frame(pal: &Palette) -> Frame {
    Frame::new()
        .fill(pal.panel)
        .inner_margin(Margin::symmetric(20, 17))
        .corner_radius(ROUND)
}

pub(super) fn record_title_font(ui: &Ui) -> FontId {
    bold(ui.painter(), 16.)
}

pub(super) fn section(ui: &mut Ui, title: &str) {
    heading(ui, title, 17.);
}
pub(super) fn small(ui: &mut Ui, message: impl Into<String>) -> Response {
    ui.label(RichText::new(message).color(colors(ui).muted).size(13.))
}
pub(super) fn badge(ui: &mut Ui, title: &str, color: Color32) {
    // A wrapping row can move an intact badge onto its next line. The fixed
    // header must fit even a very long status into the remaining space.
    let width = if ui.layout().main_wrap {
        ui.max_rect().width()
    } else {
        ui.available_width()
    }
    .max(0.);
    let inset = (width * 0.1).min(9.);
    let text = one_line(
        ui.painter(),
        title,
        body(ui.painter(), 12.5),
        color,
        width - inset * 2.,
    );
    let size = vec2((text.size().x + inset * 2.).min(width), text.size().y + 8.);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, ui.is_enabled(), title));
    let cut = text.elided;
    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 12, badge_fill(color));
        p.galley(rect.min + vec2(inset, 4.), text, color);
    }
    if cut {
        response.on_hover_text(title);
    }
}

/// Match the height and inset of the neighboring buttons.
pub(super) fn field(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).margin(Margin::symmetric(13, 8))
}

pub(super) fn action<'a>(ui: &Ui, title: &'a str) -> Button<'a> {
    let pal = colors(ui);
    // The edge stays with the widget style. It is the only part that can answer hover and focus.
    Button::new(RichText::new(title).color(pal.on_chosen))
        .fill(pal.text)
        .min_size(vec2(0., 34.))
        .corner_radius(PILL)
}
pub(super) fn secondary(title: &str) -> Button<'_> {
    Button::new(title)
        .min_size(vec2(0., 34.))
        .corner_radius(PILL)
}
pub(crate) fn option(ui: &mut Ui, title: &str, active: bool) -> Response {
    let pal = colors(ui);
    let p = ui.painter();
    let normal = p.layout_no_wrap(title.to_owned(), body(p, 14.), Color32::PLACEHOLDER);
    let strong = p.layout_no_wrap(title.to_owned(), bold(p, 14.), Color32::PLACEHOLDER);
    let width = normal.size().x.max(strong.size().x);
    let height = if ui.ctx().content_rect().height() < 700. {
        30.
    } else {
        34.
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width + 24., height), Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), active, title)
    });
    if ui.is_rect_visible(rect) {
        let (fill, ink, text) = if active {
            (
                if response.hovered() {
                    pal.chosen_hover
                } else {
                    pal.text
                },
                pal.on_chosen,
                strong,
            )
        } else if response.is_pointer_button_down_on() {
            (pal.pressed, pal.text, normal)
        } else if response.hovered() {
            (pal.hover, pal.text, normal)
        } else {
            (pal.above, pal.text, normal)
        };
        let p = ui.painter();
        p.rect_filled(rect, PILL, fill);
        focus_ring(p, &response, rect);
        p.galley(rect.center() - text.size() / 2., text, ink);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn focus_ring(p: &Painter, response: &Response, rect: Rect) {
    if response.has_focus() {
        p.rect_stroke(
            rect.expand(2.),
            PILL + 2,
            Stroke::new(1.2_f32, for_painter(p).text),
            StrokeKind::Outside,
        );
    }
}

/// Show the destination mode. The button stays in place as header actions change.
pub(super) fn appearance_button(
    ui: &mut Ui,
    current: Appearance,
    lang: super::language::Language,
) -> Option<Appearance> {
    let (next, label) = match current {
        Appearance::Dark => (Appearance::Light, lang.text("Switch to light mode")),
        Appearance::Light => (Appearance::Dark, lang.text("Switch to dark mode")),
    };
    let (rect, response) = ui.allocate_exact_size(vec2(34., 34.), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    let p = ui.painter();
    let pal = colors(ui);
    let (fill, ink) = Tone::Plain.colors(
        pal,
        response.hovered(),
        response.is_pointer_button_down_on(),
    );
    let center = rect.center();
    let stroke = Stroke::new(1.5_f32, ink);
    p.circle_filled(center, 17., fill);
    p.circle_stroke(center, 16.5, Stroke::new(1.0_f32, pal.border));
    focus_ring(p, &response, rect);
    match next {
        Appearance::Light => {
            p.circle_stroke(center, 3.7, stroke);
            for i in 0..8 {
                let spoke = egui::Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
                p.line_segment([center + spoke * 6., center + spoke * 8.], stroke);
            }
        }
        Appearance::Dark => {
            p.circle_filled(center, 7.4, ink);
            p.circle_filled(center + vec2(3., -3.), 6.5, fill);
        }
    }
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label)
        .clicked()
        .then_some(next)
}

/// How much weight a button in the window frame carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    /// The one action the window leads with.
    Primary,
    Plain,
    /// Ends a live session.
    Stop,
}

impl Tone {
    fn colors(self, pal: &Palette, over: bool, down: bool) -> (Color32, Color32) {
        let background = if down {
            pal.pressed
        } else if over {
            pal.hover
        } else {
            pal.above
        };
        match self {
            Self::Primary => (
                if down {
                    pal.muted
                } else if over {
                    pal.chosen_hover
                } else {
                    pal.text
                },
                pal.on_chosen,
            ),
            Self::Plain => (background, pal.text),
            Self::Stop if down => (pal.red, pal.on_chosen),
            Self::Stop => {
                let base = if over { pal.above } else { pal.panel };
                (base.blend(badge_fill(pal.red)), pal.red)
            }
        }
    }
}

/// A button with a symbol for the window frame. Pages use [`action`] and [`secondary`].
#[must_use = "add it to a ui"]
pub(super) struct Tool<'a> {
    glyph: Glyph,
    title: &'a str,
    tone: Tone,
}

pub(super) fn tool(glyph: Glyph, title: &str, tone: Tone) -> Tool<'_> {
    Tool { glyph, title, tone }
}

impl Widget for Tool<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let p = ui.painter();
        let compact = ui.ctx().content_rect().width() < 1080.;
        let (size, pad, gap) = if compact {
            (13., 10., 5.)
        } else {
            (14., 14., 7.)
        };
        let font = if self.tone == Tone::Primary {
            bold(p, size)
        } else {
            body(p, size)
        };
        let chrome = pad * 2. + 16. + gap;
        let text = one_line(
            p,
            self.title,
            font,
            Color32::PLACEHOLDER,
            ui.available_width() - chrome,
        );
        let cut = text.elided;
        let width = (chrome + text.size().x).min(ui.available_width().max(0.));
        let (rect, response) = ui.allocate_exact_size(vec2(width, 34.), Sense::click());
        response
            .widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), self.title));
        if ui.is_rect_visible(rect) {
            let pal = colors(ui);
            let (fill, ink) = self.tone.colors(
                pal,
                response.hovered(),
                response.is_pointer_button_down_on(),
            );
            let p = ui.painter();
            p.rect_filled(rect, PILL, fill);
            if self.tone == Tone::Plain {
                let edge = if response.hovered() {
                    pal.edge
                } else {
                    pal.border
                };
                p.rect_stroke(rect, PILL, Stroke::new(1.0_f32, edge), StrokeKind::Inside);
            }
            focus_ring(p, &response, rect);
            let p = ui.painter_at(rect);
            let (left, middle) = (rect.left() + pad, rect.center().y);
            self.glyph.paint(&p, pos2(left + 8., middle), 16., ink);
            p.galley(
                pos2(left + 16. + gap, middle - text.size().y / 2.),
                text,
                ink,
            );
        }
        let response = if cut {
            response.on_hover_text(self.title)
        } else {
            response
        };
        response.on_hover_cursor(CursorIcon::PointingHand)
    }
}

pub(super) fn number(n: Option<f64>, decimals: usize) -> String {
    n.filter(|x| x.is_finite())
        .map_or_else(|| "—".into(), |n| format!("{n:.decimals$}"))
}

pub(super) fn dot(ui: &mut Ui, color: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(10., 10.), Sense::hover());
    ui.painter().circle_filled(r.center(), 3.4, color);
}

/// Keep units on the same baseline and reserve space for them before fitting
/// a reading. A sensor with a very long value should never push its unit out.
pub(super) fn metric_row(ui: &mut Ui, metrics: &[(&str, String, &str, &str)]) {
    let pal = colors(ui);
    if metrics.is_empty() {
        return;
    }
    let compact = ui.ctx().content_rect().height() < 700. || ui.available_width() < 850.;
    let (height, inset, points) = if compact {
        (78., 16., 30.)
    } else {
        (88., 20., 34.)
    };
    let capacity = ((ui.available_width() / 150.) as usize).max(1);
    let rows = metrics.len().div_ceil(capacity);
    let columns = metrics.len().div_ceil(rows);
    let size = vec2(ui.available_width(), height * rows as f32);
    let (strip, response) = ui.allocate_exact_size(size, Sense::hover());
    let rule = Stroke::new(1.0_f32, pal.border);
    ui.painter()
        .rect_filled(strip, if compact { 18 } else { ROUND }, pal.panel);
    for (index, (heading, value, unit, hint)) in metrics.iter().enumerate() {
        let (column, row) = (index % columns, index / columns);
        // The last row can have fewer readings. Fill the strip all the way across.
        let count = columns.min(metrics.len() - row * columns);
        let size = vec2(strip.width() / count as f32, height);
        let corner = strip.min + vec2(column as f32, row as f32) * size;
        let cell = Rect::from_min_size(corner, size);
        let p = ui.painter();
        if column > 0 {
            p.vline(
                cell.left(),
                (cell.top() + 15.)..=(cell.bottom() - 15.),
                rule,
            );
        }
        if row > 0 {
            p.hline(cell.x_range(), cell.top(), rule);
        }
        let left = cell.left() + inset;
        let room = (cell.width() - 2. * inset).max(0.);
        let title = one_line(p, heading, body(p, 13.5), pal.muted, room);
        let suffix = one_line(p, unit, body(p, 13.5), pal.muted, room * 0.45);
        let room = room - suffix.size().x - 6.;
        let mut reading = p.layout_no_wrap(value.clone(), bold(p, points), pal.text);
        if reading.size().x > room {
            let font = (points * room / reading.size().x.max(1.)).clamp(16., points);
            reading = one_line(p, value, bold(p, font), pal.text, room);
        }
        let line = cell.bottom() - if compact { 16. } else { 19. };
        let end = left + reading.size().x;
        let at = pos2(left, line - baseline(&reading));
        let cut = title.elided || reading.elided || suffix.elided;
        let p = ui.painter_at(cell);
        p.galley(
            pos2(left, cell.top() + if compact { 12. } else { 14. }),
            title,
            pal.muted,
        );
        p.galley(at, reading, pal.text);
        p.galley(pos2(end + 6., line - baseline(&suffix)), suffix, pal.muted);

        let spot = ui.interact(cell, response.id.with(index), Sense::hover());
        spot.widget_info(|| {
            WidgetInfo::labeled(
                WidgetType::Label,
                ui.is_enabled(),
                format!("{heading} {value} {unit}"),
            )
        });
        if cut {
            spot.on_hover_text(format!("{heading}  {value} {unit}\n{hint}"));
        } else {
            spot.on_hover_text(*hint);
        }
    }
}

/// Alt shows the number of every page, which Alt also opens. AltGr is for typing.
fn page_keys_shown(ui: &Ui) -> bool {
    ui.input(|i| i.modifiers.alt && !i.modifiers.ctrl)
}

/// A persistent selection mark distinguishes the current destination from a
/// hovered one, including on displays where the two gray fills look alike.
pub(super) fn selection_mark(p: &Painter, rect: Rect) {
    let center = pos2(rect.left() + 2., rect.center().y);
    let bar = Rect::from_center_size(center, vec2(3., (rect.height() * 0.38).min(24.)));
    p.rect_filled(bar, 2, for_painter(p).text);
}

pub(super) fn nav_item(
    ui: &mut Ui,
    page: Page,
    selected: bool,
    height: f32,
    lang: super::language::Language,
) -> Response {
    let pal = colors(ui);
    let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let p = ui.painter();
    let compact = height < 48.;
    let ink = if selected || res.hovered() {
        pal.text
    } else {
        pal.muted
    };
    if selected || res.hovered() {
        let fill = if res.is_pointer_button_down_on() {
            pal.pressed
        } else if selected {
            pal.above
        } else {
            pal.stripe
        };
        p.rect_filled(rect, if compact { 13 } else { 17 }, fill);
    }
    if selected {
        selection_mark(p, rect);
    }
    focus_ring(p, &res, rect);
    let middle = rect.center();
    let size = if compact { 12. } else { 12.5 };
    let font = if selected {
        bold(p, size)
    } else {
        body(p, size)
    };
    let label = one_line(p, lang.text(page.label()), font, ink, rect.width() - 3.);
    let gap = if compact { 2. } else { 4. };
    let icon = if compact { 17. } else { 20. };
    let top = middle.y - (icon + gap + label.size().y) / 2.;
    Glyph::Page(page).paint(p, pos2(middle.x, top + icon / 2.), icon, ink);
    p.galley(
        pos2(middle.x - label.size().x / 2., top + icon + gap),
        label,
        ink,
    );
    if page_keys_shown(ui)
        && let Some(index) = Page::ALL.iter().position(|&p| p == page)
    {
        nav_tag(p, rect, &(index + 1).to_string());
    }
    res.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            lang.text(page.label()),
        )
    });
    res.on_hover_cursor(CursorIcon::PointingHand)
}

fn nav_tag(p: &Painter, item: Rect, text: &str) {
    let pal = for_painter(p);
    let center = item.right_top() + vec2(-9., 10.);
    p.rect_filled(Rect::from_center_size(center, vec2(18., 16.)), 8, pal.text);
    p.text(
        center,
        Align2::CENTER_CENTER,
        text,
        bold(p, 10.),
        pal.on_chosen,
    );
}

pub(super) fn nav_count(ui: &Ui, item: Rect, count: usize) {
    if !page_keys_shown(ui) {
        nav_tag(ui.painter(), item, &count.to_string());
    }
}

pub(super) fn nav_live(ui: &Ui, item: Rect, color: Color32) {
    if !page_keys_shown(ui) {
        ui.painter()
            .circle_filled(item.right_top() + vec2(-10., 11.), 3.5, color);
    }
}

/// The compact rail leaves the main area to the trace. Its last value stays
/// visible while the user works on another page.
pub(super) fn brand(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.), Sense::hover());
    let p = ui.painter();
    mark::paint(p, r.center() + vec2(-10., -8.), 24.);
    p.text(
        r.center() + vec2(0., 14.),
        Align2::CENTER_CENTER,
        "RustCapX",
        bold(p, 12.),
        colors(ui).text,
    );
}

pub(super) fn rail_value(ui: &mut Ui, value: &str, caption: &str, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.), Sense::hover());
    response.widget_info(|| {
        WidgetInfo::labeled(
            WidgetType::Label,
            ui.is_enabled(),
            format!("{caption} {value}"),
        )
    });
    let p = ui.painter();
    let pal = colors(ui);
    p.hline(
        (rect.left() + 8.)..=(rect.right() - 8.),
        rect.top(),
        Stroke::new(1.0_f32, pal.border),
    );
    let value = one_line(p, value, bold(p, 18.), color, rect.width());
    let caption = one_line(p, caption, body(p, 12.), pal.muted, rect.width());
    let center = rect.center();
    p.galley(center - value.size() / 2. - vec2(0., 6.), value, color);
    p.galley(
        center - caption.size() / 2. + vec2(0., 12.),
        caption,
        pal.muted,
    );
    response
}

/// A soft pool behind the workspace. An inexpensive, fixed-size grid keeps the
/// background independent of capture size, resolution and repaint frequency.
pub(super) fn backdrop(ctx: &Context) {
    let pal = for_context(ctx);
    let p = ctx.layer_painter(LayerId::background());
    let r = ctx.content_rect();
    const COLS: u32 = 26;
    const ROWS: u32 = 20;
    let mut mesh = egui::Mesh::default();
    for row in 0..=ROWS {
        for col in 0..=COLS {
            let fraction = vec2(col as f32 / COLS as f32, row as f32 / ROWS as f32);
            let d = (fraction - vec2(0.54, 0.18)) * vec2(1.6, 1.35);
            let s = (1. - d.length_sq()).max(0.);
            let color = pal.base.lerp_to_gamma(pal.pool, s * s);
            mesh.colored_vertex(r.min + r.size() * fraction, color);
            if row > 0 && col > 0 {
                let i = row * (COLS + 1) + col;
                mesh.add_triangle(i - COLS - 2, i - COLS - 1, i);
                mesh.add_triangle(i - COLS - 2, i, i - 1);
            }
        }
    }
    p.add(mesh);
}

/// A message above the page, which stays where it is. Returns whether it was dismissed.
/// Prompts share its layer, where the newest lies on top: an error during a prompt is readable.
pub(super) fn toast(ctx: &Context, message: &str, error: bool) -> bool {
    let pal = for_context(ctx);
    let (glyph, color, edge) = if error {
        (Glyph::Warning, pal.red, pal.red.gamma_multiply(0.55))
    } else {
        (Glyph::Info, pal.trace, pal.edge)
    };
    let width = (ctx.content_rect().width() * 0.4).clamp(340., 480.);
    let card = Frame::new()
        .fill(ctx.style().visuals.window_fill)
        .stroke(Stroke::new(1.0_f32, edge))
        .corner_radius(ROUND)
        .shadow(shadow(ctx.style().visuals.dark_mode))
        .inner_margin(Margin::symmetric(14, 12));
    let contents = |ui: &mut Ui| {
        ui.set_width(width);
        ui.horizontal_top(|ui| {
            let (spot, _) = ui.allocate_exact_size(vec2(18., 18.), Sense::hover());
            glyph.paint(ui.painter(), spot.center(), 17., color);
            let room = vec2(ui.available_width() - 88., 0.);
            ui.allocate_ui_with_layout(room, Layout::top_down(Align::Min), |ui| {
                ui.add(Label::new(RichText::new(message).size(13.5).color(pal.text)).wrap());
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                ui.small_button("Dismiss").clicked()
            })
            .inner
        })
        .inner
    };
    Area::new("notice".into())
        .order(Order::Foreground)
        .anchor(Align2::RIGHT_BOTTOM, vec2(-18., -18.))
        .show(ctx, |ui| card.show(ui, contents).inner)
        .inner
}

/// Cover the window while files hover over it.
pub(super) fn drop_target(ctx: &Context, lang: super::language::Language) {
    let pal = for_context(ctx);
    let p = ctx.layer_painter(LayerId::new(Order::Foreground, "drop_target".into()));
    let area = ctx.content_rect();
    p.rect_filled(area, 0, pal.base.gamma_multiply(0.88));
    let edge = Stroke::new(1.5_f32, pal.trace);
    p.rect_stroke(area.shrink(16.), 12, edge, StrokeKind::Inside);
    let center = area.center();
    Glyph::Open.paint(&p, center - vec2(0., 36.), 32., pal.trace);
    let title = p.layout_no_wrap(
        lang.text("Drop to open").to_owned(),
        bold(&p, 23.),
        pal.text,
    );
    let at = pos2(center.x - title.size().x / 2., center.y);
    p.galley(at, title, pal.text);
    p.text(
        center + vec2(0., 44.),
        Align2::CENTER_CENTER,
        lang.text("CSV or JSON recordings"),
        FontId::proportional(14.),
        pal.muted,
    );
}

pub(super) fn app_icon() -> IconData {
    IconData {
        rgba: crate::icon::rgba(64),
        width: 64,
        height: 64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{CentralPanel, Pos2, RawInput, Shape};

    /// Every text of one frame that is `width` points wide, and where it ended up.
    fn labels(width: f32, mut draw: impl FnMut(&mut Ui)) -> Vec<(String, Rect)> {
        let ctx = Context::default();
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 640.))),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            setup(ctx);
            CentralPanel::default()
                .frame(Frame::new())
                .show(ctx, &mut draw);
        });
        let texts = output.shapes.iter().filter_map(|s| match &s.shape {
            Shape::Text(text) => Some((
                text.galley.text().to_owned(),
                s.shape.visual_bounding_rect(),
            )),
            _ => None,
        });
        texts.collect()
    }

    /// Assistive tools and automation should find every control exactly once.
    #[test]
    fn heavier_type_still_puts_every_label_into_the_frame_once() {
        let pal = &crate::palette::DARK;
        let found = labels(900., |ui| {
            brand(ui);
            section(ui, "Frame times");
            nav_item(ui, Page::Capture, true, 54., Default::default());
            ui.add(tool(Glyph::Record, "New capture", Tone::Primary));
            option(ui, "Native Windows", true);
            badge(ui, "Synthetic", pal.gold);
        });
        for label in [
            "RustCapX",
            "Frame times",
            "Capture",
            "New capture",
            "Native Windows",
            "Synthetic",
        ] {
            let count = found.iter().filter(|(text, _)| text == label).count();
            assert_eq!(count, 1, "{label} in {found:?}");
        }
    }

    #[test]
    fn readings_stay_below_their_heading_and_inside_the_strip_at_any_width() {
        for width in [300., 620., 740., 1200.] {
            let found = labels(width, |ui| {
                metric_row(
                    ui,
                    &[
                        ("Present FPS", "1234.5".into(), "fps", ""),
                        ("P1 FPS", "98.8".into(), "fps", ""),
                        ("P99 frame time", "123456.78".into(), "ms", ""),
                        ("Stutter time", "—".into(), "%", ""),
                    ],
                );
            });
            let place = |label: &str| {
                let hits: Vec<_> = found.iter().filter(|(text, _)| text == label).collect();
                assert_eq!(hits.len(), 1, "{label} in {found:?}");
                hits[0].1
            };
            for (heading, value) in [
                ("Present FPS", "1234.5"),
                ("P1 FPS", "98.8"),
                ("P99 frame time", "123456.78"),
            ] {
                let (heading, value) = (place(heading), place(value));
                assert!(
                    (heading.left() - value.left()).abs() < 4.,
                    "{width}: {heading:?} {value:?}"
                );
                let below = value.center().y - heading.center().y;
                assert!((10.0..70.0).contains(&below), "{width}: {below}");
                assert!(value.right() <= width, "{width}: {value:?}");
            }
        }
    }

    #[test]
    fn a_long_imported_text_does_not_widen_its_badge_beyond_the_page() {
        let pal = &crate::palette::DARK;
        let title = "x".repeat(400);
        for width in [92., 156., 500.] {
            let found = labels(width, |ui| badge(ui, &title, pal.neutral));
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].0, title);
            assert!(found[0].1.right() <= width, "{found:?}");
        }
    }

    #[test]
    fn a_long_reading_leaves_its_unit_inside_its_own_column() {
        let value = "9".repeat(45);
        let found = labels(300., |ui| {
            metric_row(
                ui,
                &[
                    ("Maximum", value.clone(), "ms", ""),
                    ("Average", "95".into(), "fps", ""),
                ],
            );
        });
        let unit = found.iter().find(|(text, _)| text == "ms").unwrap().1;
        let reading = found.iter().find(|(text, _)| text == &value).unwrap().1;
        assert!(
            unit.right() <= 150. && reading.right() <= unit.left(),
            "{found:?}"
        );
    }

    #[test]
    fn translated_tools_fit_the_space_reserved_in_a_compact_header() {
        for lang in crate::desktop::language::Language::ALL {
            for (title, glyph, width) in [
                ("Open record…", Glyph::Open, 156.),
                ("Save copy", Glyph::Save, 118.),
            ] {
                let label = lang.text(title);
                let found = labels(width, |ui| {
                    let button = ui.add(tool(glyph, label, Tone::Plain));
                    assert!(button.rect.right() <= width);
                });
                assert_eq!(found.len(), 1, "{label}");
                assert_eq!(found[0].0, label);
                assert!(found[0].1.right() <= width, "{found:?}");
            }
        }
    }
}
