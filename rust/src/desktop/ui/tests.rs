//! Use the shared controls in the real desktop, with GPUI's simulated platform and DirectWrite.
//! Nothing opens a window, and no screen reader takes part: the tests read the same tree it gets.
#![cfg(debug_assertions)]
use super::*;
use crate::desktop::{Page, Profile, shell};
use gpui::{
    Bounds, Entity, Modifiers, Pixels, Point, TestAppContext, VisualTestContext,
    accesskit::{self, Live, Node, Toggled, TreeUpdate},
    size,
};

struct Screen {
    test: TestAppContext,
    app: Entity<Desktop>,
    view: VisualTestContext,
}

impl Screen {
    fn new(width: f32, height: f32) -> Self {
        let test = TestAppContext::builder()
            .with_seed(0)
            .with_text_system(gpui_platform_windows::text_system().unwrap())
            .build();
        test.update(shell::install);
        let mut screen = {
            let mut test = test;
            let (app, view) = test.add_window_view(|_, _| Desktop::default());
            Self { test, app, view }
        };
        screen.view.simulate_scale_factor_change(1.);
        screen.view.simulate_accessibility_activation();
        screen.resize(width, height);
        screen
    }

    fn resize(&mut self, width: f32, height: f32) {
        self.view
            .simulate_resize(size(gpui::px(width), gpui::px(height)));
        self.test.run_until_parked_with_frame();
    }

    fn change(&mut self, action: impl FnOnce(&mut Desktop)) {
        self.app.update(&mut self.test, |app, cx| {
            action(app);
            cx.notify();
        });
        self.test.run_until_parked_with_frame();
    }

    fn read<T>(&self, f: impl FnOnce(&Desktop) -> T) -> T {
        self.app.read_with(&self.test, |app, _| f(app))
    }

    fn press(&mut self, keys: &str) {
        self.view.simulate_keystrokes(keys);
        self.test.run_until_parked_with_frame();
    }

    fn click(&mut self, at: Point<Pixels>) {
        self.view.simulate_mouse_move(at, None, Modifiers::none());
        self.view.simulate_click(at, Modifiers::none());
        self.test.run_until_parked_with_frame();
    }

    fn tree(&mut self) -> TreeUpdate {
        self.view.update(|window, cx| {
            window.draw(cx);
            window.last_a11y_tree_update().unwrap().clone()
        })
    }

    /// The first node that fits, which has to exist.
    #[track_caller]
    fn node(&mut self, what: &str, fits: impl Fn(&Node) -> bool) -> Node {
        let tree = self.tree();
        let found = tree.nodes.into_iter().find(|(_, node)| fits(node));
        found.unwrap_or_else(|| panic!("no {what}")).1
    }

    #[track_caller]
    fn control(&mut self, name: &str) -> Node {
        self.node(name, |node| {
            node.label() == Some(name) && node.supports_action(accesskit::Action::Click)
        })
    }

    #[track_caller]
    fn field(&mut self, id: &str) -> Node {
        self.node(id, |node| node.author_id() == Some(id))
    }

    fn hears(&mut self, text: &str) -> bool {
        self.tree().nodes.iter().any(|(_, node)| {
            [node.label(), node.value()]
                .into_iter()
                .flatten()
                .any(|heard| heard.contains(text))
        })
    }

    fn type_into(&mut self, field: &str, text: &str) {
        let at = center(&self.field(field));
        self.click(at);
        self.press("ctrl-a");
        self.view.simulate_input(text);
        self.press("enter");
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.test.quit();
        self.test.run_until_parked();
    }
}

fn center(node: &Node) -> Point<Pixels> {
    let at = node.bounds().unwrap();
    gpui::point(
        gpui::px(((at.x0 + at.x1) / 2.) as f32),
        gpui::px(((at.y0 + at.y1) / 2.) as f32),
    )
}

/// Everything there is to see, with the state it needs.
type TestView = (&'static str, fn(&mut Desktop));
const VIEWS: [TestView; 21] = [
    ("Library", |app| app.select_page(Page::Library)),
    ("Capture", |app| app.select_page(Page::Capture)),
    ("Analysis", |app| app.select_page(Page::Analysis)),
    ("Compare", |app| app.select_page(Page::Compare)),
    ("Sensors", |app| app.select_page(Page::Sensors)),
    ("Overlay", |app| app.select_page(Page::Overlay)),
    ("Pacer", |app| app.select_page(Page::Pacer)),
    ("Share", |app| app.select_page(Page::Exchange)),
    ("Settings", |app| app.select_page(Page::Settings)),
    ("Consistency", Desktop::show_consistency),
    ("Sync", Desktop::show_sync),
    ("Insights", Desktop::show_insights),
    ("Graphs", Desktop::show_graphs),
    ("Budgets", Desktop::show_budgets),
    ("Report", Desktop::show_report),
    ("Replay", |app| {
        app.select_page(Page::Overlay);
        app.preview_playback_at(12.).unwrap();
    }),
    ("Large view", |app| {
        app.preview_playback_at(12.).unwrap();
        app.large_view = true;
    }),
    ("Export", Desktop::start_export),
    ("Exit", |app| app.confirm_close = true),
    ("Message", |app| app.inform("Export finished")),
    ("Error", |app| app.fail(anyhow::anyhow!("No space left"))),
];

#[test]
fn screen_readers_get_every_page_dialog_and_measurement() {
    let mut screen = Screen::new(1300., 852.);
    for (name, show) in VIEWS {
        screen.change(|app| {
            *app = Desktop::default();
            show(app);
        });
        // GPUI panics in this build when two elements share an ID, which hides one of them.
        let tree = screen.tree();
        let texts = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Label)
            .count();
        assert!(texts > 5, "{name} has {texts} texts");
        for (_, node) in &tree.nodes {
            let named = node.label().or(node.value()).is_some_and(|s| !s.is_empty());
            let group = matches!(
                node.role(),
                Role::Window | Role::Group | Role::Alert | Role::Status
            );
            assert!(named || group, "{name}: {node:?}");
        }
    }
    screen.change(|app| *app = Desktop::default());
    for text in ["Average FPS", "125.4", "Frame delivery", "7.98 ms mean"] {
        assert!(screen.hears(text), "{text}");
    }
    screen.change(|app| app.confirm_close = true);
    assert!(screen.hears("Ready to close"));
    let dialog = screen.node("dialog", |node| node.role() == Role::Dialog);
    assert!(dialog.is_modal());
}

#[test]
fn translated_controls_match_the_pacer_guide_and_close_prompt() {
    use crate::desktop::language::Language;

    let mut screen = Screen::new(1300., 1800.);
    for lang in [Language::German, Language::French, Language::Spanish] {
        screen.change(|app| {
            app.confirm_close = false;
            app.prefs.language = lang;
            app.select_page(Page::Pacer);
        });
        let target = lang.text("Target FPS");
        let check = lang.text("Check a recorded frame limit");
        assert_ne!(check, "Check a recorded frame limit");
        assert_eq!(screen.field("pace-frame-limit").label(), Some(target));
        assert!(screen.hears(check));
        assert!(screen.hears(lang.text("Test local timer")));
        let guide = lang.message(
            "Choose a foreground limit in the game. Set {} above to the same value, record gameplay, then open {}.",
            [target.to_owned(), check.to_owned()],
        );
        let at = center(&screen.control(lang.text("In-game FPS limits")));
        screen.click(at);
        assert!(screen.hears(&guide), "{lang:?}: {guide}");
        screen.click(at);
        screen.change(|app| app.confirm_close = true);
        for title in ["Return to workspace", "Close RustCapX"] {
            assert_ne!(lang.text(title), title);
            assert!(screen.hears(lang.text(title)), "{lang:?}: {title}");
        }
    }
}

#[test]
fn a_value_keeps_its_place_in_the_tree_while_it_changes() {
    let mut screen = Screen::new(1300., 852.);
    let find = |screen: &mut Screen, text: &str| {
        let tree = screen.tree();
        let node = tree
            .nodes
            .iter()
            .find(|(_, node)| node.value() == Some(text));
        node.unwrap_or_else(|| panic!("no {text}")).0
    };
    let before = find(&mut screen, "120");
    screen.change(|app| app.prefs.target = 90.);
    assert_eq!(find(&mut screen, "90"), before);
}

#[test]
fn messages_are_announced_and_errors_interrupt() {
    let mut screen = Screen::new(1300., 852.);
    for (error, role, live) in [
        (false, Role::Status, Live::Polite),
        (true, Role::Alert, Live::Assertive),
    ] {
        screen.change(|app| {
            if error {
                app.fail(anyhow::anyhow!("The disk is full"));
            } else {
                app.inform("The disk is full");
            }
        });
        let tree = screen.tree();
        let region = tree.nodes.iter().find(|(_, node)| node.role() == role);
        let region = &region.expect("a region for the message").1;
        assert_eq!(region.live(), Some(live));
        // Only what lies in the region is read, so "Dismiss" must not be.
        let inside: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(id, _)| region.children().contains(id))
            .filter_map(|(_, node)| node.value())
            .collect();
        assert_eq!(inside, ["The disk is full"]);
    }
}

#[test]
fn controls_say_what_is_selected_pressed_or_open() {
    let mut screen = Screen::new(1300., 852.);
    assert_eq!(screen.control("Pacing").is_selected(), Some(true));
    assert_eq!(screen.control("Consistency").is_selected(), Some(false));
    assert_eq!(screen.control("Consistency").role(), Role::Tab);
    assert_eq!(screen.control("Present").role(), Role::RadioButton);
    assert_eq!(screen.control("Present").toggled(), Some(Toggled::True));
    assert_eq!(screen.control("Display").toggled(), Some(Toggled::False));
    assert_eq!(screen.control("Fit Y").toggled(), Some(Toggled::False));
    let at = center(&screen.control("Fit Y"));
    screen.click(at);
    assert_eq!(screen.control("Fit Y").toggled(), Some(Toggled::True));
    // An action has no state to tell.
    let export = screen.control("Export…");
    assert_eq!((export.toggled(), export.is_selected()), (None, None));
}

#[test]
fn a_section_says_whether_it_is_open_and_looks_unlike_a_button() {
    let mut screen = Screen::new(1300., 2400.);
    screen.change(|app| app.select_page(Page::Pacer));
    let title = "In-game FPS limits";
    let heading = screen.control(title);
    assert_eq!(heading.is_expanded(), Some(false));
    let at = center(&heading);
    let edge = screen.read(|app| glass::button_edge(Palette::new(app.prefs.appearance), false));
    let outlined = |screen: &mut Screen, node: &Node| {
        let at = node.bounds().unwrap();
        screen.view.update(|window, _| {
            window.painted_quads().iter().any(|quad| {
                quad.border_color == edge
                    && (f64::from(quad.bounds.origin.x.0) - at.x0).abs() < 1.
                    && (f64::from(quad.bounds.origin.y.0) - at.y0).abs() < 1.
            })
        })
    };
    assert!(!outlined(&mut screen, &heading));
    let action = screen.control("Open comparison");
    assert!(outlined(&mut screen, &action));
    screen.click(at);
    assert_eq!(screen.control(title).is_expanded(), Some(true));
    assert!(screen.read(|app| app.page == Page::Pacer && !app.live.busy()));
    screen.press("enter");
    assert_eq!(screen.control(title).is_expanded(), Some(false));
}

#[test]
fn every_tab_stop_shows_the_same_ring() {
    // High enough that nothing is cut off.
    let mut screen = Screen::new(1300., 5200.);
    let gold = screen.read(|app| Palette::new(app.prefs.appearance).gold);
    for (name, show) in VIEWS {
        screen.change(|app| {
            *app = Desktop::default();
            show(app);
        });
        // Every tab stop has a node. Reaching more unique IDs than the tree contains
        // would mean a fresh ID is being created every time the focus moves.
        let limit = screen.tree().nodes.len();
        let mut seen = std::collections::HashSet::new();
        loop {
            screen.press("tab");
            // The keystroke already drew the frame. Read the focused node from that
            // same frame instead of redrawing and copying a complete tree on every Tab.
            let (id, node) = screen.view.update(|window, _| {
                let tree = window.last_a11y_tree_update().expect("the current frame");
                let (_, node) = tree
                    .nodes
                    .iter()
                    .find(|(id, _)| *id == tree.focus)
                    .unwrap_or_else(|| panic!("{name}: focus {:?} has no node", tree.focus));
                (tree.focus, node.clone())
            });
            if !seen.insert(id) {
                break;
            }
            assert!(
                seen.len() <= limit,
                "{name}: Tab did not cycle within {limit} nodes"
            );
            let Some(at) = node.bounds().filter(|_| node.role() != Role::Window) else {
                continue;
            };
            let ring = screen.view.update(|window, _| {
                window.painted_quads().into_iter().find(|quad| {
                    quad.border_color == gold
                        && (f64::from(quad.bounds.origin.x.0) - at.x0).abs() < 1.
                        && (f64::from(quad.bounds.origin.y.0) - at.y0).abs() < 1.
                })
            });
            assert!(ring.is_some(), "{name}: {:?} at {at:?}", node.label());
        }
        assert!(seen.len() > 1, "{name} has {} tab stops", seen.len());
    }
}

/// Relative luminance, as WCAG defines it.
fn luminance(color: Hsla) -> f32 {
    let linear = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let c = color.to_rgb();
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn buttons_fields_and_the_ring_stand_out_from_everything_around_them() {
    for mode in [Appearance::Dark, Appearance::Light] {
        let p = Palette::new(mode);
        for under in [p.bg, p.panel, p.tile] {
            assert!(contrast(p.outline, under) >= 3., "{mode:?} edge");
            let fill = under.blend(p.button);
            assert!(contrast(fill, under) >= 1.15, "{mode:?} button fill");
            assert!(contrast(p.accent, under) >= 3., "{mode:?} selected button");
            assert!(contrast(p.gold, under) >= 3., "{mode:?} ring");
            for fill in [p.button, p.button_hover, p.button_pressed] {
                let fill = under.blend(fill);
                assert!(contrast(p.text, fill) >= 4.5, "{mode:?} button text");
            }
        }
        // The gap lies between the ring and whatever fill the control has.
        assert!(contrast(p.gold, p.bg) >= 3., "{mode:?} ring and gap");
        for stop in glass::button_tint(p, true) {
            assert!(contrast(p.on_selected, gpui::rgba(stop).into()) >= 4.5);
        }
    }
}

#[test]
fn glass_keeps_metrics_readable_over_the_whole_workspace() {
    for mode in [Appearance::Dark, Appearance::Light] {
        let p = Palette::new(mode);
        let wash = glass::wash(p.dark);
        for (_, _, pixel) in wash.enumerate_pixels() {
            let under: Hsla = gpui::rgba(u32::from_be_bytes(pixel.0)).into();
            for stop in glass::metric_tint(p) {
                let tile = under.blend(gpui::rgba(stop).into());
                for ink in [p.text, p.muted] {
                    assert!(contrast(ink, tile) >= 4.5, "{mode:?} metric on {pixel:?}");
                }
            }
        }
    }
}

#[test]
fn ctrl_plus_and_minus_resize_the_interface_and_are_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let mut screen = Screen::new(1300., 852.);
    let file = dir.path().join("preferences.json");
    std::fs::write(&file, br#"{"duration_s":51,"other":9}"#).unwrap();
    screen.change(|app| {
        app.profile.file = file.clone();
        app.prefs = app.profile.load().unwrap();
        app.prefs.duration_s = 70;
        app.remember_appearance = true;
    });
    let height = |screen: &mut Screen| {
        let at: Bounds<Pixels> = screen.view.debug_bounds("page-title").unwrap();
        f32::from(at.size.height)
    };
    let plain = height(&mut screen);
    screen.press("ctrl-=");
    assert!((height(&mut screen) / plain - 1.1).abs() < 0.04);
    screen.press("ctrl-+");
    assert!((height(&mut screen) / plain - 1.25).abs() < 0.04);
    assert!(screen.hears("Interface size: 125 %"));
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(
        saved,
        serde_json::json!({"duration_s": 51, "other": 9, "zoom": 125})
    );
    screen.press("ctrl--");
    assert!((height(&mut screen) / plain - 1.1).abs() < 0.04);
    // Works in a text field and in a dialog, too.
    screen.change(Desktop::start_export);
    screen.press("ctrl-0");
    assert_eq!(height(&mut screen), plain);
    assert!(screen.read(|app| app.export_dialog.is_some()));
    assert_eq!(
        screen.read(|app| app.profile.load().unwrap().zoom),
        Zoom::default()
    );
}

#[test]
fn a_small_window_limits_the_size_and_keeps_every_page_in_reach() {
    let mut screen = Screen::new(940., 640.);
    for _ in 0..12 {
        screen.press("ctrl-=");
    }
    assert!(screen.hears("Enlarge the window"));
    for page in Page::ALL {
        screen.change(|app| app.select_page(page));
        for caption in ["page-title", "theme-switch", "nav-Library"] {
            let at = screen.view.debug_bounds(caption).unwrap();
            assert!(
                at.left() >= gpui::px(0.)
                    && at.right() <= gpui::px(940.)
                    && at.top() >= gpui::px(0.)
                    && at.bottom() <= gpui::px(640.),
                "{page:?} {caption} {at:?}"
            );
        }
    }
    // One step back is visible at once, however often the plus was pressed.
    let before = screen.view.debug_bounds("page-title").unwrap().size.height;
    screen.press("ctrl--");
    assert!(screen.view.debug_bounds("page-title").unwrap().size.height < before);
    // The chosen size returns with the room for it.
    screen.change(|app| app.set_interface_size(200.));
    screen.resize(1900., 1200.);
    let large = screen.view.debug_bounds("page-title").unwrap().size.height;
    assert!(large > before * 1.4);
}

#[test]
fn any_number_in_the_settings_file_is_a_size() {
    for (stored, percent) in [("100", 100), ("-4", 80), ("131.5", 125), ("1e9", 200)] {
        let zoom: Zoom = serde_json::from_str(stored).unwrap();
        assert_eq!(serde_json::to_string(&zoom).unwrap(), percent.to_string());
    }
    let profile = Profile::default();
    assert_eq!(profile.defaults().zoom, Zoom::default());
}

#[test]
fn number_fields_know_the_decimal_comma_and_say_what_they_take() {
    let mut screen = Screen::new(1300., 2400.);
    screen.change(Desktop::show_consistency);
    for (typed, rate) in [
        ("59,94", 59.94),
        (" 143.88 ", 143.88),
        ("60000/1001", 60000. / 1001.),
    ] {
        screen.type_into("reference-fps", typed);
        assert_eq!(screen.read(|app| app.prefs.target), rate, "{typed}");
        assert!(screen.read(|app| app.notice.is_none()), "{typed}");
    }
    assert_eq!(screen.field("reference-fps").value(), Some("59.94"));
    for typed in ["fast", "0", "1001", "1,2,3"] {
        screen.type_into("reference-fps", typed);
        assert_eq!(screen.read(|app| app.prefs.target), 60000. / 1001.);
        assert!(screen.hears("Enter 1 to 1000 FPS"), "{typed}");
        screen.change(|app| app.notice = None);
    }

    screen.change(|app| app.select_page(Page::Sensors));
    screen.type_into("log-offset", "-1,5");
    assert_eq!(screen.read(|app| app.power_offset), -1.5);
    screen.type_into("log-offset", "later");
    assert_eq!(screen.read(|app| app.power_offset), -1.5);
    assert!(screen.hears("Enter a number from -86400 to 86400."));

    screen.change(|app| app.select_page(Page::Settings));
    screen.type_into("settings-fps", "119,88");
    assert_eq!(screen.read(|app| app.prefs.target), 119.88);
    screen.type_into("settings-interval", "300,5");
    assert_eq!(screen.read(|app| app.prefs.sensor_ms), 500);
    assert!(screen.hears("Enter a whole number from 250 to 5000."));

    screen.change(Desktop::show_graphs);
    screen.change(|app| app.prefs.language = crate::desktop::language::Language::German);
    let name = screen.read(|app| app.prefs.language.text("FPS trend"));
    let trend = center(&screen.control(name));
    screen.click(trend);
    screen.type_into("trend-window", "x");
    assert!(screen.hears("Gib eine Zahl von 0.1 bis 30 ein."));
}

#[test]
fn fields_are_named_after_their_captions() {
    let mut screen = Screen::new(1300., 2400.);
    screen.change(|app| app.select_page(Page::Capture));
    for (id, name) in [
        ("record-duration", "Duration"),
        ("record-delay", "Start delay"),
    ] {
        let field = screen.field(id);
        assert_eq!(field.label(), Some(name));
        assert_eq!(field.placeholder(), Some("Seconds"));
    }
    screen.change(Desktop::show_consistency);
    assert_eq!(screen.field("reference-fps").label(), Some("Target FPS"));
    screen.change(|app| app.select_page(Page::Settings));
    assert_eq!(screen.field("settings-fps").label(), Some("Target FPS"));
}

#[test]
fn hover_help_reaches_screen_readers_on_disabled_controls_too() {
    struct Panel(Entity<Desktop>);
    impl Render for Panel {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            self.0.update(cx, |_, cx| {
                let p = Palette::new(Appearance::Dark);
                begin_frame(p, cx);
                col()
                    .child(button("go", "Go", false, false, cx, |_| ()).help("Not yet"))
                    .child(label("P1 FPS", 12., p.text).help("The slowest 1 % is below"))
                    .child(row().id("row").child(label("a", 12., p.text)).help("A row"))
            })
        }
    }
    let mut test = TestAppContext::builder()
        .with_seed(0)
        .with_text_system(gpui_platform_windows::text_system().unwrap())
        .build();
    let app = test.new(|_| Desktop::default());
    let (_, mut view) = test.add_window_view(move |_, _| Panel(app));
    view.simulate_scale_factor_change(1.);
    view.simulate_accessibility_activation();
    test.run_until_parked_with_frame();
    let tree = view.update(|window, cx| {
        window.draw(cx);
        window.last_a11y_tree_update().unwrap().clone()
    });
    for (text, disabled) in [
        ("Not yet", true),
        ("The slowest 1 % is below", false),
        ("A row", false),
    ] {
        let found = tree
            .nodes
            .iter()
            .find(|(_, n)| n.description() == Some(text));
        let (_, node) = found.unwrap_or_else(|| panic!("no {text}"));
        assert_eq!(node.is_disabled(), disabled);
        // The pointer rests on it until the help appears.
        view.simulate_mouse_move(center(node), None, Modifiers::none());
        test.advance_clock(std::time::Duration::from_secs(1));
        test.run_until_parked_with_frame();
        let shown = view.update(|window, cx| {
            window.draw(cx);
            let tree = window.last_a11y_tree_update().unwrap();
            tree.nodes.iter().any(|(_, n)| n.value() == Some(text))
        });
        assert!(shown, "{text} stays hidden");
    }
    test.quit();
}
