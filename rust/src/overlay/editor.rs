//! Edits a [`Layout`] beside a preview in which metrics can be picked and moved.

use super::hud::Hud;
use super::layout::Scheme;
use super::layout::{
    Anchor, Arrangement, GRAPH_CEILING_MS, GRAPH_FRAMES, GRAPH_HEIGHT, GraphStyle, HISTORY_RUNS,
    INK, Item, Metric, OFFSET, PANEL_OPACITY, Preset, Rgb, SCALE, TARGET_FPS, TEXT_OPACITY,
    Typeface, WIDTH,
};
use super::monitors::{Choice, Monitors};
use super::orbit::{INTERVAL_S, PixelOrbit, RADIUS_PX};
use super::{Layout, Readout, screen};
use crate::desktop::option;
use crate::palette::colors;
use eframe::egui::{
    self, Align, Align2, Color32, ComboBox, CursorIcon, DragValue, FontId, Grid, Id, Label,
    Painter, Rangef, Rect, Response, RichText, Sense, Slider, Stroke, StrokeKind, Ui, UiBuilder,
    Vec2, Widget, WidgetInfo, WidgetType, pos2, vec2,
};
use std::ops::RangeInclusive;

// The editor selection is independent of the colors stored in each preset.
const PICK: Rgb = Rgb([255; 3]);
const HINT: Rgb = Rgb([182, 186, 191]);

mod scene;

const SETTINGS_WIDTH: f32 = 296.0;
const COLUMN_GAP: f32 = 22.0;
const PREVIEW_HEIGHT: f32 = 250.0;
/// Least size of the picture of a preset.
const CARD: Vec2 = vec2(128.0, 106.0);
const ROUNDING: f32 = 14.0;
/// Where the metric picked in the preview or in the list is kept.
const PICKED: &str = "picked";
/// Where the HUD is until the user chooses another monitor.
const MAIN_MONITOR: &str = "Main monitor";

/// Shows the settings of `layout` beside a live preview of `readout`. It belongs into a vertical
/// scroll area and needs 660 points of width for its two columns.
///
/// Values out of range are repaired. To find out whether the user changed something, compare the
/// layout with a copy.
pub fn editor(ui: &mut Ui, layout: &mut Layout, readout: &Readout) {
    *layout = layout.normalized();
    let id = Id::new("HUD editor");
    ui.scope(|ui| {
        ui.visuals_mut().slider_trailing_fill = true;
        presets(ui, id, layout, readout);
        ui.add_space(6.0);
        columns(ui, |ui, column| {
            if column == 0 {
                preview(ui, id, layout, readout);
                ui.add_space(6.0);
                metrics(ui, id, layout, readout);
            } else {
                settings(ui, id, layout, readout);
            }
        });
    });
}

/// Adds a wide column and one for settings, side by side where there is room for both.
fn columns(ui: &mut Ui, mut add: impl FnMut(&mut Ui, usize)) {
    let area = ui.available_rect_before_wrap();
    let split = area.right() - SETTINGS_WIDTH;
    if split - COLUMN_GAP - area.left() < 340.0 {
        add(ui, 0);
        ui.add_space(6.0);
        add(ui, 1);
        return;
    }
    let sides = [
        Rangef::new(area.left(), split - COLUMN_GAP),
        Rangef::new(split, area.right()),
    ];
    let mut bottom = area.top();
    for (index, side) in sides.into_iter().enumerate() {
        let mut column = ui.new_child(
            UiBuilder::new()
                .id_salt(("column", index))
                .max_rect(Rect::from_x_y_ranges(side, area.y_range()))
                .layout(egui::Layout::top_down(Align::Min)),
        );
        add(&mut column, index);
        bottom = bottom.max(column.min_rect().bottom());
    }
    let used = Rect::from_min_max(area.min, pos2(area.right(), bottom));
    ui.advance_cursor_after_rect(used);
}

fn title(ui: &mut Ui, text: &str) {
    let color = ui.visuals().text_color();
    ui.label(RichText::new(text).size(15.0).strong().color(color));
}

fn note(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text).size(12.0).color(colors(ui).muted));
}

fn presets(ui: &mut Ui, id: Id, layout: &mut Layout, readout: &Readout) {
    let before = id.with("before the last preset");
    let mut chosen = None;
    ui.horizontal(|ui| {
        title(ui, "Presets");
        ui.add_space(8.);
        for (name, scheme) in [("Graphite", Scheme::Graphite), ("Classic", Scheme::Classic)] {
            let mut picture = layout.clone();
            scheme.apply(&mut picture);
            if option(ui, name, picture == *layout)
                .on_hover_text("Change panel, label and metric colors. Keeps the current arrangement. Use Undo to restore custom colors.")
                .clicked()
            {
                chosen = Some(picture);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            let reset = ui.button("Reset");
            let hint = "Standard layout, position and colors";
            if reset.on_hover_text(hint).clicked() {
                chosen = Some(Layout::graphite());
            }
            let earlier = ui.data(|data| data.get_temp::<Layout>(before));
            if let Some(earlier) = earlier {
                let undo = ui.button("Undo");
                let hint = "Back to the layout before the last preset or reset";
                if undo.on_hover_text(hint).clicked() {
                    ui.data_mut(|data| data.remove::<Layout>(before));
                    *layout = earlier;
                }
            }
        });
    });

    let gap = ui.spacing().item_spacing.x;
    let width = ui.available_width() + gap;
    let per_row = (width / (CARD.x + gap)).floor();
    let per_row = per_row.clamp(1.0, Preset::ALL.len() as f32);
    let size = vec2((width / per_row - gap).floor().max(0.0), CARD.y);
    ui.horizontal_wrapped(|ui| {
        for preset in Preset::ALL {
            let mut picture = layout.clone();
            preset.apply(&mut picture);
            let is_active = picture == *layout;
            if card(ui, id, preset, is_active, &picture, readout, size).clicked() {
                chosen = Some(picture);
            }
        }
    });

    if let Some(chosen) = chosen
        && chosen != *layout
    {
        let replaced = std::mem::replace(layout, chosen);
        ui.data_mut(|data| data.insert_temp(before, replaced));
    }
}

/// A preset as a picture of the HUD it makes.
fn card(
    ui: &mut Ui,
    id: Id,
    preset: Preset,
    is_active: bool,
    layout: &Layout,
    readout: &Readout,
    size: Vec2,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        let kind = WidgetType::RadioButton;
        WidgetInfo::selected(kind, ui.is_enabled(), is_active, preset.name())
    });
    if ui.is_rect_visible(rect) {
        let visuals = ui.visuals();
        let (edge, words): (Color32, Color32) = if is_active {
            (colors(ui).text, colors(ui).text)
        } else if response.hovered() || response.has_focus() {
            (colors(ui).muted, visuals.text_color())
        } else {
            let border = visuals.widgets.noninteractive.bg_stroke;
            (border.color, visuals.text_color())
        };
        let painter = ui.painter_at(rect);
        let edge = Stroke::new(1.0_f32, edge);
        let back = visuals.extreme_bg_color;
        painter.rect(rect, ROUNDING, back, edge, StrokeKind::Inside);
        let (picture, caption) = rect.split_top_bottom_at_y(rect.bottom() - 28.0);
        painter.text(
            caption.center() - vec2(0.0, 2.0),
            Align2::CENTER_CENTER,
            preset.name(),
            FontId::proportional(13.0),
            words,
        );
        if let Some(hud) = Hud::new(ui.ctx(), layout, readout) {
            let room = picture.shrink2(vec2(11.0, 10.0));
            // What does not fit at a legible size is cut off.
            let unit = (room.size() / hud.size).min_elem().clamp(0.42, 0.8);
            let slack = (room.size() - unit * hud.size).max(Vec2::ZERO);
            let painter = painter.with_clip_rect(room.expand(1.0));
            let origin = room.min + 0.5 * slack;
            hud.paint(&painter, id.with(preset), origin, unit, layout, readout);
        }
    }
    response.on_hover_text(preset.hint())
}

/// The corner of the screen the HUD hangs in, with the HUD at its real size. A click picks a
/// metric, a drag moves it to the place of another one.
fn preview(ui: &mut Ui, id: Id, layout: &mut Layout, readout: &Readout) {
    let zoom = ui.ctx().zoom_factor();
    let size = vec2(ui.available_width(), PREVIEW_HEIGHT);
    let hud = Hud::new(ui.ctx(), layout, readout);
    let real = layout.scale / zoom;
    let unit = hud.as_ref().map_or(real, |hud| {
        let fit = ((size - Vec2::splat(24.0)) / hud.size).min_elem();
        real.min(fit.max(0.1))
    });

    let scene_id = id.with("bright scene");
    let mut bright = ui
        .data(|data| data.get_temp::<bool>(scene_id))
        .unwrap_or(false);
    ui.horizontal(|ui| {
        title(ui, "Preview");
        if unit < 0.995 * real {
            note(ui, format!("Shown at {:.0} %", 100.0 * unit / real));
        }
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if option(ui, "Bright scene", bright).clicked() {
                bright = true;
            }
            if option(ui, "Dark scene", !bright).clicked() {
                bright = false;
            }
        });
    });
    ui.data_mut(|data| data.insert_temp(scene_id, bright));

    let (rect, stage) = ui.allocate_exact_size(size, Sense::CLICK);
    let painter = ui.painter_at(rect);
    scene::draw(&painter, rect, bright);
    if stage.clicked() {
        ui.data_mut(|data| data.remove::<Metric>(id.with(PICKED)));
    }
    let Some(hud) = hud else {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "No metric is shown. Choose one below.",
            FontId::proportional(14.0),
            if bright { INK.into() } else { HINT.into() },
        );
        return;
    };
    let offset = Vec2::from(layout.offset) / zoom;
    let corner = layout.anchor.place(offset, unit * hud.size, rect.size());
    let origin = rect.min + corner.to_vec2();
    hud.paint(&painter, id.with("preview"), origin, unit, layout, readout);

    let area = |cell: Rect| {
        let corner = origin + unit * cell.min.to_vec2();
        Rect::from_min_size(corner, unit * cell.size())
    };
    let (mut held, mut dropped) = (None, None);
    for &(metric, cell) in &hud.cells {
        let cell = area(cell);
        let response = ui
            .interact(cell, id.with(("cell", metric)), Sense::CLICK | Sense::DRAG)
            .on_hover_and_drag_cursor(CursorIcon::Grab);
        if response.clicked() || response.drag_started() {
            pick(ui, id, metric);
        }
        if response.dragged() {
            held = Some(metric);
        }
        if response.drag_stopped() {
            dropped = Some(metric);
        }
        if response.hovered() {
            outline(&painter, cell, HINT);
        }
    }
    let picked = ui.data(|data| data.get_temp::<Metric>(id.with(PICKED)));
    if let Some((_, cell)) = hud.cells.iter().find(|cell| Some(cell.0) == picked) {
        outline(&painter, area(*cell), PICK);
    }

    // Outside of the preview, a drag ends without moving anything.
    let pointer = ui.ctx().pointer_interact_pos();
    let Some(pointer) = pointer.filter(|pointer| rect.contains(*pointer)) else {
        return;
    };
    let distance = |cell: Rect| area(cell).distance_sq_to_pos(pointer);
    let nearest = hud
        .cells
        .iter()
        .min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)));
    let Some((place, cell)) = nearest else {
        return;
    };
    if held.is_some_and(|held| held != *place) {
        painter.rect_filled(area(*cell).expand(2.0), 4.0, PICK.fade(0.25));
    }
    if let Some(metric) = dropped {
        layout.move_to(metric, *place);
        ui.ctx().request_repaint();
    }
}

fn outline(painter: &Painter, cell: Rect, color: Rgb) {
    let stroke = Stroke::new(1.0_f32, color);
    painter.rect_stroke(cell.expand(2.0), 4.0, stroke, StrokeKind::Outside);
}

fn pick(ui: &Ui, id: Id, metric: Metric) {
    ui.data_mut(|data| data.insert_temp(id.with(PICKED), metric));
}

/// Every metric in the order of the HUD, shown or not. The handle at the left and the arrows at the
/// right change the order.
fn metrics(ui: &mut Ui, id: Id, layout: &mut Layout, readout: &Readout) {
    title(ui, "Metrics");
    let pal = colors(ui);
    let count = layout.items.len();
    let height = ui.spacing().interact_size.y + 4.0;
    let size = vec2(ui.available_width(), count as f32 * height);
    let (list, _) = ui.allocate_exact_size(size, Sense::hover());
    let border = ui.visuals().widgets.noninteractive.bg_stroke;
    let back = ui.visuals().extreme_bg_color;
    ui.painter()
        .rect(list, ROUNDING, back, border, StrokeKind::Inside);

    let picked = ui.data(|data| data.get_temp::<Metric>(id.with(PICKED)));
    let mut step = None;
    for (index, item) in layout.items.iter_mut().enumerate() {
        let metric = item.metric;
        let top = list.top() + index as f32 * height;
        let row = Rect::from_x_y_ranges(list.x_range(), top..=top + height);
        let (grip, rest) = row.split_left_right_at_x(row.left() + 30.0);
        let body = ui.interact(row, id.with(("row", metric)), Sense::CLICK);
        let handle = ui
            .interact(grip, id.with(("grip", metric)), Sense::DRAG)
            .on_hover_and_drag_cursor(CursorIcon::Grab);
        if body.clicked() || handle.drag_started() {
            pick(ui, id, metric);
        }
        if handle.dragged()
            && let Some(pointer) = handle.interact_pointer_pos()
        {
            let to = (pointer.y - list.top()) / height;
            let to = to.clamp(0.0, (count - 1) as f32) as usize;
            if to != index {
                step = Some((index, to));
            }
        }

        let fill = if handle.dragged() {
            pal.text.gamma_multiply(0.18)
        } else if picked == Some(metric) {
            pal.text.gamma_multiply(0.09)
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(row.shrink(1.0), ROUNDING, fill);
        if index > 0 {
            ui.painter().hline(row.x_range(), row.top(), border);
        }
        for x in [-2.0, 2.0] {
            for y in [-4.0, 0.0, 4.0] {
                let dot = grip.center() + vec2(x + 2.0, y);
                ui.painter().circle_filled(dot, 1.1, pal.muted);
            }
        }

        // An id of its own lets a row keep the focus and an open color picker while it moves.
        let mut line = ui.new_child(
            UiBuilder::new()
                .id(id.with(("line", metric)))
                .max_rect(rest.shrink2(vec2(6.0, 0.0)))
                .layout(egui::Layout::left_to_right(Align::Center)),
        );
        let color = if item.show {
            line.visuals().text_color()
        } else {
            pal.muted
        };
        let name = RichText::new(metric.name()).color(color);
        line.checkbox(&mut item.show, name);
        line.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if ui.add_enabled(index + 1 < count, arrow(false)).clicked() {
                step = Some((index, index + 1));
            }
            if ui.add_enabled(index > 0, arrow(true)).clicked() {
                step = Some((index, index - 1));
            }
            ui.add_space(4.0);
            tint(ui, item);
            ui.add_space(4.0);
            let reading = RichText::new(metric.reading(readout)).size(13.0);
            ui.add(Label::new(reading.color(pal.text)).selectable(false));
        });
    }
    if let Some((from, to)) = step {
        layout.shift(from, to);
        ui.ctx().request_repaint();
    }
}

fn arrow(up: bool) -> impl Widget {
    move |ui: &mut Ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
        let name = if up { "Move up" } else { "Move down" };
        response.widget_info(|| {
            let kind = WidgetType::Button;
            WidgetInfo::labeled(kind, ui.is_enabled(), name)
        });
        let visuals = ui.style().interact(&response);
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(rect, 4.0, visuals.weak_bg_fill);
        }
        let tip = if up { -2.0 } else { 2.0 };
        let points = [vec2(-4.0, -tip), vec2(0.0, tip), vec2(4.0, -tip)]
            .map(|offset| rect.center() + offset);
        let stroke = Stroke::new(1.5_f32, visuals.text_color());
        ui.painter().line(points.to_vec(), stroke);
        response.on_hover_text(name)
    }
}

fn tint(ui: &mut Ui, item: &mut Item) {
    let mut color = item.tint();
    let button = color_button(ui, &mut color);
    let button = button.on_hover_text("Color. Right-click for the standard one.");
    if button.changed() {
        item.color = Some(color);
    }
    if button.secondary_clicked() {
        item.color = None;
    }
}

fn color_button(ui: &mut Ui, color: &mut Rgb) -> Response {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size = vec2(26.0, 18.0);
        // The picker returns the color converted there and back, so take it only after a change.
        let mut picked = color.0;
        let response = ui.color_edit_button_srgb(&mut picked);
        if response.changed() {
            color.0 = picked;
        }
        response
    })
    .inner
}

fn settings(ui: &mut Ui, id: Id, layout: &mut Layout, readout: &Readout) {
    ui.spacing_mut().slider_width = 104.0;

    title(ui, "Position");
    monitor(ui, id.with("monitor"), layout);
    map(ui, id, layout, readout);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let mut anchor = layout.anchor;
        ComboBox::from_id_salt(id.with("anchor"))
            .width(124.0)
            .selected_text(anchor.name())
            .show_ui(ui, |ui| {
                for option in Anchor::ALL {
                    ui.selectable_value(&mut anchor, option, option.name());
                }
            });
        if anchor != layout.anchor {
            layout.hang_at(anchor);
        }
        let left = if anchor.is_centered() { -OFFSET } else { 0.0 };
        for (offset, name, range) in [(0, "X ", left..=OFFSET), (1, "Y ", 0.0..=OFFSET)] {
            let value = DragValue::new(&mut layout.offset[offset]);
            ui.add(value.range(range).prefix(name).max_decimals(0));
        }
    });
    form(ui, id.with("position"), |ui| {
        percent(ui, "Scale", &mut layout.scale, SCALE);
    });
    pixel_orbit(ui, id.with("pixel orbit"), &mut layout.pixel_orbit);

    ui.add_space(6.0);
    title(ui, "Arrangement");
    let arrangements = [
        (Arrangement::List, "List"),
        (Arrangement::Tiles, "Tiles"),
        (Arrangement::Strip, "Strip"),
    ];
    choice(ui, &mut layout.arrangement, &arrangements);
    ui.checkbox(&mut layout.headline, "Large first metric");
    let is_strip = layout.arrangement == Arrangement::Strip;
    form(ui, id.with("arrangement"), |ui| {
        let name = if is_strip { "Graph width" } else { "Width" };
        pixels(ui, name, &mut layout.width, WIDTH);
    });

    ui.add_space(6.0);
    title(ui, "Look");
    form(ui, id.with("look"), |ui| {
        ui.label("Colors");
        ui.horizontal(|ui| {
            color_button(ui, &mut layout.panel);
            ui.label("Panel");
            ui.add_space(4.0);
            color_button(ui, &mut layout.labels);
            ui.label("Labels");
        });
        ui.end_row();
        percent(ui, "Panel", &mut layout.panel_opacity, PANEL_OPACITY);
        percent(ui, "Text", &mut layout.text_opacity, TEXT_OPACITY);
        ui.label("Numbers");
        let typefaces = [
            (Typeface::Interface, "Interface"),
            (Typeface::Monospace, "Monospace"),
        ];
        choice(ui, &mut layout.numbers, &typefaces);
        ui.end_row();
    });

    ui.add_space(6.0);
    title(ui, "Graph");
    let is_shown = layout.shows(Metric::Graph);
    if !is_shown {
        note(ui, "The frame time graph is hidden.");
    }
    ui.add_enabled_ui(is_shown, |ui| {
        let graph = &mut layout.graph;
        form(ui, id.with("graph"), |ui| {
            ui.label("Style");
            let styles = [
                (GraphStyle::Line, "Line"),
                (GraphStyle::Area, "Area"),
                (GraphStyle::Bars, "Bars"),
            ];
            choice(ui, &mut graph.style, &styles);
            ui.end_row();
            if !is_strip {
                pixels(ui, "Height", &mut graph.height, GRAPH_HEIGHT);
            }
            ui.label("Frames");
            ui.add(Slider::new(&mut graph.frames, GRAPH_FRAMES));
            ui.end_row();

            ui.label("Scale");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let is_automatic = graph.ceiling_ms.is_none();
                if ui.selectable_label(is_automatic, "Auto").clicked() {
                    graph.ceiling_ms = None;
                }
                if ui.selectable_label(!is_automatic, "Fixed").clicked() && is_automatic {
                    graph.ceiling_ms = Some(33.0);
                }
                if let Some(ms) = &mut graph.ceiling_ms {
                    let value = DragValue::new(ms).range(GRAPH_CEILING_MS).speed(0.2);
                    ui.add(value.max_decimals(1).suffix(" ms"));
                }
            });
            ui.end_row();

            ui.label("Target");
            ui.horizontal(|ui| {
                let mut has_target = graph.target_fps.is_some();
                if ui.checkbox(&mut has_target, "Line at").changed() {
                    graph.target_fps = has_target.then_some(60.0);
                }
                if let Some(fps) = &mut graph.target_fps {
                    let value = DragValue::new(fps).range(TARGET_FPS);
                    ui.add(value.max_decimals(0).suffix(" FPS"));
                }
            });
            ui.end_row();
        });
    });

    ui.add_space(6.0);
    title(ui, "Run history");
    let is_shown = layout.shows(Metric::History);
    let text = if is_shown {
        "Completed runs of a benchmark series. P1 and 1% low need at least 100 frames."
    } else {
        "The run history is hidden."
    };
    note(ui, text);
    ui.add_enabled_ui(is_shown, |ui| {
        form(ui, id.with("history"), |ui| {
            ui.label("Runs");
            ui.add(Slider::new(&mut layout.history_runs, HISTORY_RUNS));
            ui.end_row();
        });
    });
}

/// The monitor the HUD is on. Nothing else in the editor looks for the connected ones, and this
/// only does once the user opens the list.
fn monitor(ui: &mut Ui, id: Id, layout: &mut Layout) {
    let text = match &layout.monitor {
        None => MAIN_MONITOR.to_owned(),
        Some(choice) if is_missing(ui, choice) => format!("{} (not connected)", choice.name),
        Some(choice) => choice.name.clone(),
    };
    ComboBox::from_id_salt(id)
        .width(ui.available_width().min(SETTINGS_WIDTH))
        .truncate()
        .selected_text(text)
        .show_ui(ui, |ui| {
            let monitors = Monitors::look(ui.ctx());
            let chosen = layout.monitor.as_ref();
            let chosen = chosen.and_then(|choice| monitors.find(choice));
            let main = ui.selectable_label(layout.monitor.is_none(), MAIN_MONITOR);
            let hint = "Whichever Windows uses as the main display";
            if main.on_hover_text(hint).clicked() {
                layout.monitor = None;
            }
            for (line, monitor) in monitors.lines() {
                if ui.selectable_label(chosen == Some(monitor), line).clicked() {
                    layout.monitor = Some(monitor.choice());
                }
            }
        });
    if let Some(choice) = &layout.monitor
        && is_missing(ui, choice)
    {
        let name = &choice.name;
        let text =
            format!("{name} is not connected. The HUD stays on the main monitor until it is back.");
        note(ui, text);
    }
}

fn is_missing(ui: &Ui, choice: &Choice) -> bool {
    Monitors::known(ui.ctx()).lacks(choice)
}

/// Like the rest of the position, the pixel orbit also counts for an imported design.
fn pixel_orbit(ui: &mut Ui, id: Id, orbit: &mut PixelOrbit) {
    let hint = "Moves the overlay by one pixel per interval, so that text at rest does not burn \
                into the screen. It stays within the range and never gets closer to the edges.";
    ui.checkbox(&mut orbit.enabled, "OLED pixel orbit")
        .on_hover_text(hint);
    if !orbit.enabled {
        return;
    }
    form(ui, id, |ui| {
        ui.label("Interval");
        let interval = DragValue::new(&mut orbit.interval_s).range(INTERVAL_S);
        ui.add(interval.speed(1.0).suffix(" s"));
        ui.end_row();
        ui.label("Range");
        ui.add(Slider::new(&mut orbit.radius_px, RADIUS_PX).suffix(" px"));
        ui.end_row();
    });
}

/// The monitor in small, with the HUD to drag into place.
fn map(ui: &mut Ui, id: Id, layout: &mut Layout, readout: &Readout) {
    let monitors = Monitors::known(ui.ctx());
    let choice = layout.monitor.as_ref();
    let stage = monitors.home(choice).map(|monitor| monitor.stage);
    // The HUD is on the main monitor while its own is not connected.
    let name = match choice {
        Some(choice) if !monitors.lacks(choice) => choice.name.clone(),
        _ => MAIN_MONITOR.to_owned(),
    };
    // In logical pixels, like the offset. The zoom of the app is no part of them.
    let monitor = ui.ctx().zoom_factor() * screen(ui.ctx(), stage);
    let hud = Hud::new(ui.ctx(), layout, readout);
    let size = layout.scale * hud.map_or(vec2(120.0, 40.0), |hud| hud.size);

    let width = ui.available_width();
    let ratio = (width / monitor.x).min(190.0 / monitor.y);
    let (area, _) = ui.allocate_exact_size(vec2(width, ratio * monitor.y), Sense::hover());
    let frame = Rect::from_center_size(area.center(), ratio * monitor);
    let response = ui
        .interact(frame, id.with("map"), Sense::DRAG)
        .on_hover_and_drag_cursor(CursorIcon::Grab);

    let grab_id = id.with("grab");
    if response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let pointer = (pointer - frame.min) / ratio;
        let mut is_moving = response.drag_delta() != Vec2::ZERO;
        if response.drag_started() {
            let corner = layout.anchor.place(layout.offset.into(), size, monitor);
            let block = Rect::from_min_size(corner, size);
            let grab = if block.contains(pointer.to_pos2()) {
                pointer - corner.to_vec2()
            } else {
                // A press beside the HUD brings it there, held by its center.
                is_moving = true;
                0.5 * size
            };
            ui.data_mut(|data| data.insert_temp(grab_id, grab));
        }
        if is_moving {
            let grab = ui.data(|data| data.get_temp::<Vec2>(grab_id));
            let corner = (pointer - grab.unwrap_or(0.5 * size)).to_pos2();
            let (anchor, offset) = Anchor::nearest(corner, size, monitor);
            layout.anchor = anchor;
            // Steps of 8 pixels. Adding 0 turns -0 into 0.
            layout.offset = [offset.x, offset.y].map(|x| 8.0 * (x / 8.0).round() + 0.0);
        }
    }

    let pal = colors(ui);
    let painter = ui.painter_at(frame);
    let border = ui.visuals().widgets.noninteractive.bg_stroke;
    let back = ui.visuals().extreme_bg_color;
    painter.rect(frame, 5.0, back, border, StrokeKind::Inside);
    painter.text(
        frame.center(),
        Align2::CENTER_CENTER,
        name,
        FontId::proportional(12.0),
        pal.muted,
    );
    for anchor in Anchor::ALL {
        let point = frame.shrink(9.0).lerp_inside(anchor.factor());
        if anchor == layout.anchor {
            painter.circle_filled(point, 3.0, pal.text);
        } else {
            painter.circle_filled(point, 2.0, pal.muted.gamma_multiply(0.6));
        }
    }
    let corner = layout.anchor.place(layout.offset.into(), size, monitor);
    let block = Rect::from_min_size(
        frame.min + ratio * corner.to_vec2(),
        (ratio * size).max(vec2(8.0, 5.0)),
    );
    let fill = pal
        .text
        .gamma_multiply(if response.dragged() { 0.5 } else { 0.3 });
    painter.rect(
        block,
        2.0,
        fill,
        Stroke::new(1.0_f32, pal.text),
        StrokeKind::Inside,
    );
}

/// Rows of a name and a control.
fn form(ui: &mut Ui, id: Id, add: impl FnOnce(&mut Ui)) {
    Grid::new(id)
        .num_columns(2)
        .min_col_width(80.0)
        .spacing(vec2(12.0, 8.0))
        .show(ui, add);
}

fn choice<T: Copy + PartialEq>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.spacing_mut().button_padding.x = 9.0;
        for (option, name) in options {
            ui.selectable_value(value, *option, *name);
        }
    });
}

fn pixels(ui: &mut Ui, name: &str, value: &mut f32, range: RangeInclusive<f32>) {
    ui.label(name);
    let slider = Slider::new(value, range).step_by(1.0).fixed_decimals(0);
    ui.add(slider.suffix(" px"));
    ui.end_row();
}

fn percent(ui: &mut Ui, name: &str, value: &mut f32, range: RangeInclusive<f32>) {
    ui.label(name);
    let whole = |part: f32| (100.0 * part).round();
    let mut percent = whole(*value);
    let range = whole(*range.start())..=whole(*range.end());
    let slider = Slider::new(&mut percent, range)
        .step_by(1.0)
        .fixed_decimals(0);
    // Written back only after a change, because the slider shows a rounded value.
    if ui.add(slider.suffix(" %")).changed() {
        *value = percent / 100.0;
    }
    ui.end_row();
}
