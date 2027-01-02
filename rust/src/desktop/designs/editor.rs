// Adapted from RustBurner. Copyright (c) 2026 Afterglow contributors.
// Distributed under the MIT license in rust/notices/RustBurner-MIT.txt.
//! Session-only editor state. All controls target the review copy while a layout is pending.
use super::Desktop;
use crate::desktop::{input, scrollbar::Scrollbar, ui::*};
use crate::overlay::{
    Layout, Readout,
    layout::{
        Arrangement, GRAPH_CEILING_MS, GRAPH_FRAMES, GRAPH_HEIGHT, GraphStyle, HISTORY_RUNS,
        Metric, PANEL_OPACITY, Preset, Rgb, Scheme, TARGET_FPS, TEXT_OPACITY, Typeface, WIDTH,
    },
};
use gpui::{Context, Div, MouseButton, Role, SharedString, Stateful, Window, div, prelude::*, rgb};
use std::ops::RangeInclusive;

mod position;

#[derive(Clone, Copy, Default, PartialEq)]
enum Section {
    #[default]
    Metrics,
    Position,
    Style,
    Graph,
    Presets,
}

#[derive(Default)]
pub(super) struct Editor {
    section: Section,
    selected: Option<Metric>,
    scroll: gpui::ScrollHandle,
    scrollbar: Scrollbar,
    tint: Option<Tint>,
    undo: Option<Layout>,
    pub(super) bright: bool,
    position: position::Position,
}

impl Desktop {
    pub(super) fn edit_layout(&mut self) -> &mut Layout {
        self.designs
            .pending
            .as_mut()
            .map_or(&mut self.prefs.layout, |profile| &mut profile.layout)
    }

    fn choose_layout(&mut self, next: Layout) {
        let current = self.edit_layout();
        if *current != next {
            let previous = std::mem::replace(current, next);
            self.designs.editor.undo = Some(previous);
        }
    }

    fn undo_preset(&mut self) {
        if let Some(previous) = self.designs.editor.undo.take() {
            *self.edit_layout() = previous;
        }
    }

    pub(super) fn layout_editor(&mut self, cx: &mut Context<Self>, values: &Readout) -> Div {
        let lang = self.prefs.language;
        let layout = self.edit_layout().normalized();
        if *self.edit_layout() != layout {
            *self.edit_layout() = layout.clone();
        }
        let p = colors(cx);
        let editor = &self.designs.editor;
        let section = editor.section;
        let mut tabs = row().flex_wrap().gap(px(5.));
        for (index, (tab, title)) in [
            (Section::Metrics, lang.text("Metrics")),
            (Section::Position, lang.text("Position")),
            (Section::Style, lang.text("Appearance")),
            (Section::Graph, lang.text("Graph & history")),
            (Section::Presets, lang.text("Presets")),
        ]
        .into_iter()
        .enumerate()
        {
            tabs = tabs.child(
                button(
                    ("layout-tab", index),
                    title,
                    section == tab,
                    true,
                    cx,
                    move |app| {
                        let editor = &mut app.designs.editor;
                        editor.section = tab;
                        editor.tint = None;
                        editor.position = Default::default();
                    },
                )
                .debug_selector(|| format!("layout-tab-{index}"))
                .px(px(9.)),
            );
        }
        let picture = self.designs.pictures.picture(&layout, values, None);
        let extent = picture.extent;
        let mut preview = card(p)
            .child(
                row()
                    .flex_wrap()
                    .child(heading(lang.text("Preview"), p))
                    .child(div().flex_1())
                    .child(button(
                        "dark-preview",
                        lang.text("Dark scene"),
                        !editor.bright,
                        true,
                        cx,
                        |app| app.designs.editor.bright = false,
                    ))
                    .child(button(
                        "bright-preview",
                        lang.text("Bright scene"),
                        editor.bright,
                        true,
                        cx,
                        |app| app.designs.editor.bright = true,
                    )),
            )
            .child(picture.scene(&layout, self, cx));
        if extent.x > 0. {
            preview = preview.child(label(
                format!("{:.0} × {:.0} logical px · Drag a metric to reorder it. The preview shrinks to fit.", extent.x, extent.y),
                13.,
                p.muted,
            ));
        }
        if let Some(tint) = editor.tint {
            preview = preview.child(tint.picker(lang, &layout, cx));
        }
        let controls = match section {
            Section::Metrics => self.metrics_editor(&layout, values, cx),
            Section::Position => {
                preview = preview.child(editor.position.map(lang, &layout, extent, cx));
                editor.position.controls(lang, &layout, cx)
            }
            Section::Style => style(lang, &layout, cx),
            Section::Graph => graph(lang, &layout, cx),
            Section::Presets => self.preset_editor(&layout, values, cx),
        };
        // Wrap the controls underneath the preview in narrow windows.
        let pane = || div().min_w(px(360.)).flex_1();
        col().child(tabs).child(
            div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap(px(12.))
                .child(pane().child(preview))
                .child(pane().child(card(p).child(controls))),
        )
    }

    fn preset_editor(&mut self, layout: &Layout, values: &Readout, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let mut controls = row()
            .flex_wrap()
            .child(button(
                "layout-undo",
                lang.text("Undo"),
                false,
                self.designs.editor.undo.is_some(),
                cx,
                Self::undo_preset,
            ))
            .child(button(
                "layout-reset",
                lang.text("Reset"),
                false,
                true,
                cx,
                |app| app.choose_layout(Layout::graphite()),
            ));
        for (name, scheme) in [("Graphite", Scheme::Graphite), ("Classic", Scheme::Classic)] {
            let mut next = layout.clone();
            scheme.apply(&mut next);
            controls = controls.child(button(name, name, next == *layout, true, cx, move |app| {
                app.choose_layout(next.clone());
            }));
        }
        let mut list = col().child(heading(lang.text("Presets"), p)).child(controls)
            .child(label(lang.text("Graphite and Classic change colors only. Undo restores the layout before your last preset or reset."), 13., p.muted));
        let samples = self.designs.pictures.presets(layout, values);
        for (i, preset) in Preset::ALL.into_iter().enumerate() {
            let mut next = layout.clone();
            preset.apply(&mut next);
            list = list.child(
                row()
                    .child(
                        div()
                            .w(px(112.))
                            .h(px(72.))
                            .flex_none()
                            .bg(p.bg)
                            .rounded(px(8.))
                            .p(px(4.))
                            .child(samples[i].clone().thumbnail(p)),
                    )
                    .child(
                        col()
                            .gap(px(4.))
                            .flex_1()
                            .min_w(px(0.))
                            .child(row().child(button(
                                ("layout-preset", i),
                                preset.name(),
                                next == *layout,
                                true,
                                cx,
                                move |app| app.choose_layout(next.clone()),
                            )))
                            .child(label(preset.hint(), 12., p.muted)),
                    ),
            );
        }
        list
    }

    fn select_metric(&mut self, metric: Metric) {
        if let Some(index) = self
            .edit_layout()
            .items
            .iter()
            .position(|item| item.metric == metric)
        {
            self.designs.editor.scroll.scroll_to_item(index);
        }
        let editor = &mut self.designs.editor;
        editor.selected = Some(metric);
        editor.section = Section::Metrics;
        editor.tint = Some(Tint::Metric(metric));
    }

    fn move_metric(&mut self, source: Metric, target: Metric) {
        self.edit_layout().move_to(source, target);
        self.select_metric(source);
    }

    pub(super) fn metric_target(
        &self,
        metric: Metric,
        preview: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = colors(cx);
        let selected = self.designs.editor.selected == Some(metric);
        let scope = if preview {
            "preview-metric"
        } else {
            "layout-metric"
        };
        let edge = if preview { gpui::white() } else { p.blue };
        let target = row()
            .id((scope, metric as usize))
            .debug_selector(|| format!("{scope}-{metric:?}"))
            .role(Role::Button)
            .aria_label(metric.name())
            .cursor_grab()
            .rounded(px(4.))
            .border_1()
            .border_color(if selected {
                edge
            } else {
                gpui::transparent_black()
            })
            .hover(move |s| s.border_color(edge.opacity(0.7)))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.select_metric(metric);
                cx.notify();
            }))
            .on_drag(DragMetric(metric), |metric, _, _, cx| cx.new(|_| *metric))
            .drag_over::<DragMetric>(move |s, _, _, _| s.border_color(edge).bg(edge.opacity(0.24)))
            .on_drop(cx.listener(move |app, source: &DragMetric, _, cx| {
                app.move_metric(source.0, metric);
                cx.notify();
            }));
        if preview {
            target
        } else {
            target
                .min_w(px(0.))
                .flex_1()
                .h(px(32.))
                .px(px(5.))
                .reachable(p)
                .when(selected, |d| d.bg(p.tile))
                .children(focus::mark(cx))
        }
    }

    fn metrics_editor(&self, layout: &Layout, values: &Readout, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let mut list = col()
            .id("layout-metrics")
            .track_scroll(&self.designs.editor.scroll)
            .gap(px(4.))
            .max_h(px(400.))
            .overflow_y_scroll();
        for (i, item) in layout.items.iter().enumerate() {
            let metric = item.metric;
            let key = metric as usize;
            let tint = Tint::Metric(metric);
            let mut line = row()
                .gap(px(4.))
                .w_full()
                .flex_none()
                .child(
                    toggle(
                        ("layout-visible", key),
                        "",
                        item.show,
                        true,
                        cx,
                        move |app, checked| {
                            if let Some(item) = app
                                .edit_layout()
                                .items
                                .iter_mut()
                                .find(|item| item.metric == metric)
                            {
                                item.show = checked;
                            }
                        },
                    )
                    .aria_label(
                        self.prefs
                            .language
                            .message("Show {}", [metric.name().to_owned()]),
                    )
                    .w(px(35.))
                    .px(px(2.))
                    .gap(px(0.)),
                )
                .child(
                    self.metric_target(metric, false, cx)
                        .child(label("⠿", 14., p.muted).flex_none())
                        .child(
                            label(metric.name(), 13., if item.show { p.text } else { p.muted })
                                .truncate()
                                .flex_1()
                                .min_w(px(0.)),
                        )
                        .child(
                            label(metric.reading(values), 12., p.muted)
                                .truncate()
                                .max_w(px(88.)),
                        ),
                )
                .child(tint.swatch(layout, cx));
            for (id, text, name, at) in [
                ("layout-up", "↑", lang.text("Move up"), i.checked_sub(1)),
                ("layout-down", "↓", lang.text("Move down"), Some(i + 1)),
            ] {
                let place = at.and_then(|j| layout.items.get(j)).map(|item| item.metric);
                line = line.child(
                    button((id, key), text, false, place.is_some(), cx, move |app| {
                        if let Some(place) = place {
                            app.move_metric(metric, place);
                        }
                    })
                    .aria_label(format!("{name} · {}", metric.name()))
                    .size(px(26.))
                    .px(px(0.)),
                );
            }
            list = list.child(line);
        }
        col()
            .child(row().child(heading(lang.text("Metrics"), p)).child(label(
                format!(
                    "{} visible",
                    layout.items.iter().filter(|it| it.show).count()
                ),
                13.,
                p.muted,
            )))
            .child(
                div()
                    .relative()
                    .pr(px(10.))
                    .child(list)
                    .child(self.designs.editor.scrollbar.draw(
                        &self.designs.editor.scroll,
                        10.,
                        p.muted,
                    )),
            )
            .child(label(
                lang.text("Select a row to edit its color. Drag it or use the arrows to change the order."),
                13.,
                p.muted,
            ))
    }
}

#[derive(Clone, Copy)]
struct DragMetric(Metric);

impl Render for DragMetric {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        label(self.0.name(), 13., gpui::white())
            .bg(gpui::black().opacity(0.9))
            .rounded(px(8.))
            .px(px(10.))
            .py(px(6.))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tint {
    Metric(Metric),
    Panel,
    Labels,
}

impl Tint {
    fn name(self) -> &'static str {
        match self {
            Self::Metric(metric) => metric.name(),
            Self::Panel => "Panel",
            Self::Labels => "Labels",
        }
    }

    fn key(self) -> usize {
        match self {
            Self::Metric(metric) => metric as usize,
            Self::Panel => Metric::ALL.len(),
            Self::Labels => Metric::ALL.len() + 1,
        }
    }

    fn get(self, layout: &Layout) -> Rgb {
        match self {
            Self::Metric(metric) => layout
                .items
                .iter()
                .find(|i| i.metric == metric)
                .map_or_else(|| metric.color(), |i| i.tint()),
            Self::Panel => layout.panel,
            Self::Labels => layout.labels,
        }
    }

    fn set(self, layout: &mut Layout, value: Option<Rgb>) {
        match self {
            Self::Metric(metric) => {
                if let Some(item) = layout.items.iter_mut().find(|i| i.metric == metric) {
                    item.color = value;
                }
            }
            Self::Panel => layout.panel = value.unwrap_or_else(|| Layout::default().panel),
            Self::Labels => layout.labels = value.unwrap_or_else(|| Layout::default().labels),
        }
    }

    fn swatch(self, layout: &Layout, cx: &mut Context<Desktop>) -> Stateful<Div> {
        let p = colors(cx);
        let Rgb([r, g, b]) = self.get(layout);
        button(
            ("layout-color", self.key()),
            "",
            false,
            true,
            cx,
            move |app| {
                if let Self::Metric(metric) = self {
                    app.select_metric(metric);
                } else {
                    app.designs.editor.tint = Some(self);
                }
            },
        )
        .aria_label(format!("{} color", self.name()))
        .size(px(26.))
        .px(px(0.))
        .gap(px(0.))
        .border_color(p.border)
        .child(
            div()
                .size(px(17.))
                .rounded(px(5.))
                .bg(rgb(u32::from_be_bytes([0, r, g, b]))),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |app, _, _, cx| {
                self.set(app.edit_layout(), None);
                cx.notify();
            }),
        )
    }

    fn picker(
        self,
        lang: crate::desktop::language::Language,
        layout: &Layout,
        cx: &mut Context<Desktop>,
    ) -> Div {
        let p = colors(cx);
        let color = self.get(layout);
        let mut pane = col()
            .gap(px(5.))
            .child(heading(format!("{} color", self.name()), p))
            .child(
                row()
                    .flex_wrap()
                    .child(input::commit_field(
                        ("tint-hex", self.key()),
                        String::from(color),
                        (format!("{} color", self.name()), "#RRGGBB"),
                        106.,
                        cx,
                        move |app, value| {
                            let hex = value.trim().trim_start_matches('#');
                            if let Ok(color) = Rgb::try_from(format!("#{hex}")) {
                                self.set(app.edit_layout(), Some(color));
                            } else {
                                app.inform(
                                    app.prefs
                                        .language
                                        .text("Enter a six-digit hex color, such as #54E0B1."),
                                );
                            }
                        },
                    ))
                    .child(button(
                        "reset-color",
                        lang.text("Default"),
                        false,
                        true,
                        cx,
                        move |app| self.set(app.edit_layout(), None),
                    ))
                    .child(button(
                        "close-color",
                        lang.text("Done"),
                        false,
                        true,
                        cx,
                        |app| app.designs.editor.tint = None,
                    )),
            );
        for (i, (id, channel)) in [
            ("tint-red", lang.text("Red")),
            ("tint-green", lang.text("Green")),
            ("tint-blue", lang.text("Blue")),
        ]
        .into_iter()
        .enumerate()
        {
            pane = pane.child(slider(
                id,
                channel,
                color.0[i] as f32,
                (0.0..=255., 1., ""),
                cx,
                move |app, value| {
                    let layout = app.edit_layout();
                    let mut next = self.get(layout);
                    next.0[i] = value as u8;
                    self.set(layout, Some(next));
                },
            ));
        }
        pane
    }
}

pub(super) fn slider(
    id: &'static str,
    title: &'static str,
    value: f32,
    (range, step, unit): (RangeInclusive<f32>, f32, &'static str),
    cx: &mut Context<Desktop>,
    change: impl Fn(&mut Desktop, f32) + Copy + 'static,
) -> Div {
    let p = colors(cx);
    let digits = if step >= 1. {
        0
    } else if step >= 0.1 {
        1
    } else {
        2
    };
    let (min, max) = range.into_inner();
    let apply = move |app: &mut Desktop, value: f32| {
        if value.is_finite() {
            change(app, snap(value, step).clamp(min, max));
        }
    };
    row()
        .w_full()
        .gap(px(6.))
        .child(label(title, 13., p.muted).w(px(86.)).flex_none())
        .child(
            input::slider(
                id,
                value.into(),
                min.into(),
                max.into(),
                step.into(),
                cx,
                move |app, n| apply(app, n as f32),
            )
            .named(title),
        )
        .child(input::commit_field(
            SharedString::from(format!("{id}-value")),
            format!("{value:.digits$}"),
            title,
            72.,
            cx,
            move |app, text| {
                if let Some(value) = app.typed_number(&text, min..=max) {
                    apply(app, value);
                }
            },
        ))
        .child(label(unit, 12., p.muted).w(px(26.)).flex_none())
}

/// The nearest step. One such as 0.1 has no exact value, and a multiple of it would show as 8.400001
/// on the HUD. The number of steps in 1 is exact.
fn snap(value: f32, step: f32) -> f32 {
    let (value, step) = (f64::from(value), f64::from(step));
    let snapped = if step < 1. {
        let per_unit = (1. / step).round();
        (value * per_unit).round() / per_unit
    } else {
        (value / step).round() * step
    };
    snapped as f32
}

fn style(
    lang: crate::desktop::language::Language,
    layout: &Layout,
    cx: &mut Context<Desktop>,
) -> Div {
    let p = colors(cx);
    let mut options = row().flex_wrap();
    for (i, (value, name)) in [
        (Arrangement::List, lang.text("List")),
        (Arrangement::Tiles, lang.text("Tiles")),
        (Arrangement::Strip, lang.text("Strip")),
    ]
    .into_iter()
    .enumerate()
    {
        options = options.child(button(
            ("layout-arrangement", i),
            name,
            layout.arrangement == value,
            true,
            cx,
            move |app| app.edit_layout().arrangement = value,
        ));
    }
    let mut fonts = row().flex_wrap();
    for (i, (value, name)) in [
        (Typeface::Interface, lang.text("Interface")),
        (Typeface::Monospace, lang.text("Monospace")),
    ]
    .into_iter()
    .enumerate()
    {
        fonts = fonts.child(button(
            ("layout-typeface", i),
            name,
            layout.numbers == value,
            true,
            cx,
            move |app| app.edit_layout().numbers = value,
        ));
    }
    let width = if layout.arrangement == Arrangement::Strip {
        lang.text("Graph width")
    } else {
        lang.text("Width")
    };
    col()
        .child(heading(lang.text("Arrangement"), p))
        .child(options)
        .child(row().child(toggle(
            "layout-headline",
            lang.text("Large first metric"),
            layout.headline,
            true,
            cx,
            |app, on| app.edit_layout().headline = on,
        )))
        .child(slider(
            "layout-width",
            width,
            layout.width,
            (WIDTH, 1., "px"),
            cx,
            |app, n| app.edit_layout().width = n,
        ))
        .child(heading(lang.text("Colors and opacity"), p))
        .child(
            row()
                .child(Tint::Panel.swatch(layout, cx))
                .child(label(lang.text("Panel"), 13., p.text))
                .child(Tint::Labels.swatch(layout, cx))
                .child(label(lang.text("Labels"), 13., p.text)),
        )
        .child(slider(
            "panel-opacity",
            lang.text("Panel"),
            layout.panel_opacity * 100.,
            (percent(PANEL_OPACITY), 1., "%"),
            cx,
            |app, n| app.edit_layout().panel_opacity = n / 100.,
        ))
        .child(slider(
            "text-opacity",
            lang.text("Text"),
            layout.text_opacity * 100.,
            (percent(TEXT_OPACITY), 1., "%"),
            cx,
            |app, n| app.edit_layout().text_opacity = n / 100.,
        ))
        .child(heading("Numbers", p))
        .child(fonts)
}

fn percent(range: RangeInclusive<f32>) -> RangeInclusive<f32> {
    (range.start() * 100.).round()..=(range.end() * 100.).round()
}

fn graph(
    lang: crate::desktop::language::Language,
    layout: &Layout,
    cx: &mut Context<Desktop>,
) -> Div {
    let p = colors(cx);
    let graph = layout.graph;
    let mut pane = col().child(heading(lang.text("Frame time graph"), p));
    if layout.shows(Metric::Graph) {
        let mut styles = row().flex_wrap();
        for (i, (value, name)) in [
            (GraphStyle::Line, lang.text("Line")),
            (GraphStyle::Area, lang.text("Area")),
            (GraphStyle::Bars, lang.text("Bars")),
        ]
        .into_iter()
        .enumerate()
        {
            styles = styles.child(button(
                ("graph-style", i),
                name,
                graph.style == value,
                true,
                cx,
                move |app| app.edit_layout().graph.style = value,
            ));
        }
        pane = pane.child(styles);
        if layout.arrangement != Arrangement::Strip {
            pane = pane.child(slider(
                "graph-height",
                lang.text("Height"),
                graph.height,
                (GRAPH_HEIGHT, 1., "px"),
                cx,
                |app, n| app.edit_layout().graph.height = n,
            ));
        }
        pane = pane
            .child(slider(
                "graph-frames",
                lang.text("Frames"),
                graph.frames as f32,
                (
                    *GRAPH_FRAMES.start() as f32..=*GRAPH_FRAMES.end() as f32,
                    1.,
                    "",
                ),
                cx,
                |app, n| app.edit_layout().graph.frames = n as usize,
            ))
            .child(
                row()
                    .flex_wrap()
                    .child(button(
                        "graph-auto",
                        lang.text("Auto"),
                        graph.ceiling_ms.is_none(),
                        true,
                        cx,
                        |app| app.edit_layout().graph.ceiling_ms = None,
                    ))
                    .child(button(
                        "graph-fixed",
                        lang.text("Fixed"),
                        graph.ceiling_ms.is_some(),
                        true,
                        cx,
                        |app| {
                            app.edit_layout().graph.ceiling_ms.get_or_insert(33.);
                        },
                    )),
            );
        if let Some(ms) = graph.ceiling_ms {
            pane = pane.child(slider(
                "graph-ceiling",
                lang.text("Ceiling"),
                ms,
                (GRAPH_CEILING_MS, 0.1, "ms"),
                cx,
                |app, n| app.edit_layout().graph.ceiling_ms = Some(n),
            ));
        }
        pane = pane.child(row().child(toggle(
            "graph-target",
            lang.text("Target line"),
            graph.target_fps.is_some(),
            true,
            cx,
            |app, on| app.edit_layout().graph.target_fps = on.then_some(60.),
        )));
        if let Some(fps) = graph.target_fps {
            pane = pane.child(slider(
                "graph-rate",
                lang.text("Target"),
                fps,
                (TARGET_FPS, 1., "FPS"),
                cx,
                |app, n| app.edit_layout().graph.target_fps = Some(n),
            ));
        }
    } else {
        pane = pane.child(label(
            lang.text("The frame time graph is hidden. Enable it in Metrics."),
            13.,
            p.muted,
        ));
    }
    pane = pane.child(heading(lang.text("Run history"), p));
    if layout.shows(Metric::History) {
        pane.child(label(
            lang.text(
                "Completed runs of a benchmark series. P1 and 1% low need at least 100 frames.",
            ),
            13.,
            p.muted,
        ))
        .child(slider(
            "history-runs",
            lang.text("Runs"),
            layout.history_runs as f32,
            (
                *HISTORY_RUNS.start() as f32..=*HISTORY_RUNS.end() as f32,
                1.,
                "",
            ),
            cx,
            |app, n| app.edit_layout().history_runs = n as usize,
        ))
    } else {
        pane.child(label(
            lang.text("The run history is hidden. Enable it in Metrics."),
            13.,
            p.muted,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::profile::{Design, Profile};

    fn review() -> Desktop {
        let mut app = Desktop::default();
        app.preview_design(Design::Editable(Profile {
            layout: Layout::default(),
            visible: 4,
            omitted: None,
        }));
        app
    }

    #[test]
    fn a_slider_leaves_no_more_digits_than_its_step_has() {
        let (min, max) = GRAPH_CEILING_MS.into_inner();
        for tenths in (10. * min) as u16..=(10. * max) as u16 {
            // As the slider and the arrow keys add up their steps.
            let ceiling = snap(f32::from(tenths) * 0.1, 0.1);
            let expected = format!("{:.1}", f64::from(tenths) / 10.);
            let expected = expected.strip_suffix(".0").unwrap_or(&expected);
            assert_eq!(ceiling.to_string(), expected);
        }
        assert_eq!(snap(1.2349, 0.01), 1.23);
        assert_eq!((snap(66.4, 1.), snap(66.5, 1.)), (66., 67.));
        assert_eq!((snap(-3.6, 1.), snap(13., 5.)), (-4., 15.));
    }

    #[test]
    fn preset_undo_and_color_reset_follow_the_reviewed_metric_after_reordering() {
        let mut app = review();
        let before = app.prefs.layout.clone();
        let tint = Tint::Metric(Metric::Fps);
        tint.set(app.edit_layout(), Some(Rgb([17, 22, 33])));
        app.move_metric(Metric::Fps, Metric::P1);
        let edited = app.edit_layout().clone();
        assert_eq!(edited.items[1].metric, Metric::Fps);
        let mut next = edited.clone();
        Preset::Strip.apply(&mut next);
        app.choose_layout(next);
        app.undo_preset();
        assert_eq!(app.edit_layout(), &edited);
        assert_eq!(tint.get(app.edit_layout()), Rgb([17, 22, 33]));
        tint.set(app.edit_layout(), None);
        assert_eq!(tint.get(app.edit_layout()), Metric::Fps.color());
        assert_eq!(app.prefs.layout, before);
    }

    #[test]
    #[cfg(all(windows, debug_assertions))]
    fn native_tabs_and_preview_drag_only_edit_the_review_copy() {
        let mut test = gpui::TestAppContext::builder()
            .with_seed(0)
            .with_text_system(
                gpui_platform_windows::text_system().expect("DirectWrite initialization"),
            )
            .build();
        let (app, mut window) = test.add_window_view(|_, _| review());
        let original = app.read_with(&test, |app, _| app.prefs.layout.clone());
        window.simulate_resize(gpui::size(px(1360.), px(1120.)));
        test.run_until_parked_with_frame();
        let mods = gpui::Modifiers::none();
        for (selector, section) in [
            ("layout-tab-1", Section::Position),
            ("layout-tab-2", Section::Style),
            ("layout-tab-3", Section::Graph),
            ("layout-tab-4", Section::Presets),
            ("layout-tab-0", Section::Metrics),
        ] {
            let center = window.debug_bounds(selector).unwrap().center();
            window.simulate_mouse_move(center, None, mods);
            window.simulate_click(center, mods);
            test.run_until_parked_with_frame();
            assert!(app.read_with(&test, |app, _| app.designs.editor.section == section));
        }
        let source = window.debug_bounds("preview-metric-Fps").unwrap().center();
        let target = window.debug_bounds("preview-metric-P1").unwrap().center();
        window.simulate_mouse_move(source, None, mods);
        window.simulate_mouse_down(source, MouseButton::Left, mods);
        window.simulate_mouse_move(
            source + gpui::point(px(10.), px(0.)),
            MouseButton::Left,
            mods,
        );
        window.simulate_mouse_move(target, MouseButton::Left, mods);
        window.simulate_mouse_up(target, MouseButton::Left, mods);
        test.run_until_parked_with_frame();
        app.read_with(&test, |app, _| {
            let draft = &app.designs.pending.as_ref().unwrap().layout;
            assert_eq!(draft.items[1].metric, Metric::Fps);
            assert_eq!(app.prefs.layout, original);
            assert!(!app.live.hud && !app.live.busy() && !app.jobs.busy());
        });
        test.quit();
        test.run_until_parked();
    }
}
