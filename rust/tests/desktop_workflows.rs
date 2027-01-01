//! Exercise navigation and controls through egui input only. No OS mouse or
//! keyboard events, file pickers, live sources or timer probes are used.
#![cfg(feature = "desktop")]

use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, vec2};
use rustcapx::{
    desktop::{Desktop, Page},
    model::{Frame, Run, Session},
};

struct Window {
    ctx: Context,
    app: Desktop,
    screen: Rect,
    labels: Vec<(String, Rect)>,
    background: Vec<egui::Color32>,
}

impl Window {
    fn new(width: f32, height: f32) -> Self {
        Self {
            ctx: Context::default(),
            app: Desktop::default(),
            screen: Rect::from_min_size(Pos2::ZERO, vec2(width, height)),
            labels: Vec::new(),
            background: Vec::new(),
        }
    }
    fn pass(&mut self, events: Vec<Event>) {
        let input = RawInput {
            screen_rect: Some(self.screen),
            events,
            ..Default::default()
        };
        let output = self.ctx.run(input, |ctx| self.app.draw(ctx));
        self.labels.clear();
        self.background.clear();
        for item in output.shapes {
            let bounds = item.shape.visual_bounding_rect();
            if !item.clip_rect.intersects(bounds) || !self.screen.intersects(bounds) {
                continue;
            }
            match item.shape {
                Shape::Text(text) => self.labels.push((text.galley.text().to_owned(), bounds)),
                Shape::Mesh(mesh) if bounds.width() >= 300. && bounds.height() >= 50. => {
                    self.background
                        .extend(mesh.vertices.iter().map(|v| v.color));
                }
                _ => {}
            }
        }
    }
    fn open(&mut self, page: Page) {
        self.app.select_page(page);
        for _ in 0..3 {
            self.pass(Vec::new());
        }
    }
    fn present(&self, label: &str) -> bool {
        self.labels.iter().any(|(text, _)| text == label)
    }
    fn at(&self, label: &str) -> Rect {
        let mut hits = self.labels.iter().filter(|(text, _)| text == label);
        let found = hits
            .next()
            .unwrap_or_else(|| panic!("Missing {label:?} in {:?}", self.labels));
        assert!(hits.next().is_none(), "Ambiguous {label:?}");
        assert!(self.screen.contains_rect(found.1), "Clipped {label:?}");
        found.1
    }
    fn click(&mut self, label: &str) {
        let pos = self.at(label).center();
        self.click_at(pos);
    }
    fn click_at(&mut self, pos: Pos2) {
        for pressed in [true, false] {
            self.pass(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        self.pass(vec![Event::PointerGone]);
        self.pass(Vec::new());
    }
}

#[test]
fn appearance_can_change_from_settings_or_the_header_without_resetting_the_session() {
    for size in [[940., 640.], [1300., 852.]] {
        let mut view = Window::new(size[0], size[1]);
        view.open(Page::Settings);
        let dark = view.ctx.style();
        assert!(dark.visuals.dark_mode);
        view.at("Appearance");
        view.click("Light");
        let light = view.ctx.style();
        assert!(!light.visuals.dark_mode);
        assert_ne!(dark.visuals.panel_fill, light.visuals.panel_fill);
        assert_eq!(dark.text_styles, light.text_styles);
        view.click("Dark");
        assert!(view.ctx.style().visuals.dark_mode);
        view.open(Page::Pacer);
        view.click("60");
        let switch = Pos2::new(size[0] - 29., 29.);
        view.click_at(switch);
        view.at("16.667 ms budget");
        assert!(!view.ctx.style().visuals.dark_mode);
        view.open(Page::Overlay);
        view.at("Graphite");
        assert!(!view.present("Undo"));
        view.click_at(switch);
        assert!(view.ctx.style().visuals.dark_mode);
        assert!(!view.present("Undo"));
        view.at("Replay open run");
    }
}

#[test]
fn pacer_shares_the_budget_with_analysis_and_the_scale_can_be_reset() {
    for size in [[940., 740.], [1300., 852.]] {
        let mut view = Window::new(size[0], size[1]);
        view.open(Page::Pacer);
        view.click("60");
        view.click("Strict");
        view.at("16.667 ms budget");
        view.open(Page::Analysis);
        view.at("Budget  16.67 ms");
        view.click("Fit Y");
        view.at("Fitted scale");
        view.click("Fit Y");
        assert!(!view.present("Fitted scale"));
    }
}

#[test]
fn capture_duration_and_delay_presets_edit_separate_fields_at_both_widths() {
    for width in [940., 1300.] {
        let mut view = Window::new(width, 852.);
        view.open(Page::Capture);
        view.click("15s");
        view.click("5s");
        view.at("15 s");
        view.at("5 s");
        view.at("Start capture");
        view.click("Example replay");
        view.at("Start replay");
        assert!(!view.present("Read hardware sensors"));
        view.click("Native Windows");
        view.at("15 s");
        view.at("5 s");
        view.at("PID");
    }
}

#[test]
fn long_monitoring_never_extends_the_next_recording() {
    for width in [940., 1300.] {
        let mut view = Window::new(width, 852.);
        view.open(Page::Capture);
        view.click("15s");
        view.click("Monitor only");
        view.at("Monitor for");
        view.click("4h");
        view.at("14400 s");
        view.at("Start monitoring");
        view.click("Record");
        view.at("15 s");
        view.at("Start capture");
        view.click("Monitor only");
        view.at("14400 s");
    }
}

#[test]
fn library_can_compare_a_pin_from_each_record_without_opening_a_file_picker() {
    let mut view = Window::new(1060., 1080.);
    view.app
        .open_session(Session {
            title: "Test capture".into(),
            runs: vec![Run {
                frames: (0..150)
                    .map(|i| Frame {
                        time_s: f64::from(i) / 100.,
                        present_ms: Some(10.),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        })
        .unwrap();
    view.open(Page::Library);
    view.click("Pin");
    // The inactive example opens on its longest run.
    let second = view
        .labels
        .iter()
        .find(|(label, _)| label.starts_with("Pin run "))
        .expect("a shortcut for the other record")
        .0
        .clone();
    view.click(&second);
    view.click("Compare pinned (2)");
    view.at("Pinned runs");
    view.at("Run details");
    assert!(view.present("100.00"));
}

#[test]
fn overlay_schemes_can_be_changed_and_immediately_undone() {
    let mut view = Window::new(940., 770.);
    view.open(Page::Overlay);
    view.at("Graphite");
    assert!(!view.present("Undo"));
    view.click("Graphite");
    assert!(!view.present("Undo"));
    view.click("Classic");
    view.click("Undo");
    assert!(!view.present("Undo"));
    view.click("Graphite");
    assert!(!view.present("Undo"));
    view.at("Replay open run");
    assert!(!view.present("Stop monitoring"));
}

#[test]
fn scene_controls_change_the_editor_backdrop_without_starting_replay() {
    let mut view = Window::new(1300., 940.);
    view.open(Page::Overlay);
    let night = view.background.clone();
    assert!(!night.is_empty());
    view.click("Bright scene");
    assert_ne!(view.background, night);
    view.click("Dark scene");
    assert_eq!(view.background, night);
    view.at("Replay open run");
    view.click("Set up game HUD");
    view.at("Start monitoring");
    view.at("PID");
    view.at("On");
    assert!(!view.present("Stop monitoring"));
}
