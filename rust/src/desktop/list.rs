//! Lists that scroll within a page. The bar beside one shows that it holds more than fits, and the
//! keyboard reaches all of it.
use super::{Desktop, library::library_tip, scrollbar::Scrollbar, ui::*};
use gpui::{
    AnyElement, App, Context, Div, ElementId, FocusHandle, KeyDownEvent, MouseButton, Pixels, Role,
    ScrollHandle, ScrollStrategy, Stateful, UniformListScrollHandle, WeakEntity, Window, div,
    prelude::*, uniform_list,
};
use std::{cell::Cell, rc::Rc};

/// The room for the bar.
pub(super) const BAR: f32 = 10.;
/// The height of a row that is a [`choice`].
pub(super) const CHOICE: f32 = 38.;

type Draw = Rc<dyn Fn(&mut Desktop, usize, bool, &mut Context<Desktop>) -> Option<Stateful<Div>>>;
type Act = Rc<dyn Fn(&mut Desktop, usize)>;

/// Rows of one height, as many as there are. Only those in view exist and Tab could not get to the
/// others, so the list is a single tab stop, and the arrow keys lead through it.
#[derive(IntoElement)]
pub(super) struct List {
    id: ElementId,
    name: &'static str,
    rows: usize,
    height: f32,
    shown: usize,
    at: usize,
    draw: Draw,
    follow: Option<Act>,
    keys: Vec<(&'static str, Act)>,
    popup: bool,
    tall: bool,
    desktop: WeakEntity<Desktop>,
}

/// A list with room for `shown` rows of a height. `draw` gets the index of a row and whether the
/// keyboard is there.
pub(super) fn list(
    id: impl Into<ElementId>,
    name: &'static str,
    rows: usize,
    (height, shown): (f32, usize),
    cx: &Context<Desktop>,
    draw: impl Fn(&mut Desktop, usize, bool, &mut Context<Desktop>) -> Option<Stateful<Div>> + 'static,
) -> List {
    List {
        id: id.into(),
        name,
        rows,
        height,
        shown,
        at: 0,
        draw: Rc::new(draw),
        follow: None,
        keys: Vec::new(),
        popup: false,
        tall: false,
        desktop: cx.weak_entity(),
    }
}

impl List {
    /// Where the keyboard starts, and where it goes once the app says something else.
    pub fn at(mut self, row: usize) -> Self {
        self.at = row;
        self
    }

    /// Tells the app where the keyboard or a click went.
    pub fn follow(mut self, act: impl Fn(&mut Desktop, usize) + 'static) -> Self {
        self.follow = Some(Rc::new(act));
        self
    }

    /// What a key does with the row the keyboard is at.
    pub fn on_key(
        mut self,
        key: &'static str,
        act: impl Fn(&mut Desktop, usize) + 'static,
    ) -> Self {
        self.keys.push((key, Rc::new(act)));
        self
    }

    /// The list belongs to the button that opens it. It takes the keyboard from there, and the
    /// first key that does something returns it.
    pub fn popup(mut self) -> Self {
        self.popup = true;
        self
    }

    /// The list is what its page is about, so it shows more rows in a high window.
    pub fn tall(mut self) -> Self {
        self.tall = true;
        self
    }
}

struct Keyboard {
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    bar: Scrollbar,
    at: usize,
    /// What the app said last.
    told: usize,
    opener: Option<FocusHandle>,
    wheel: Wheel,
}

/// Where a list was before the wheel turned.
type Wheel = Rc<Cell<Pixels>>;

/// Keeps the page still while the wheel moves a list on it. At either end of the list the page
/// goes on.
fn hold_page(area: Div, scroll: &ScrollHandle, wheel: &Wheel) -> Div {
    let (scroll, wheel) = (scroll.clone(), wheel.clone());
    wheel.set(scroll.offset().y);
    area.on_scroll(move |_, _, cx| {
        let offset = scroll.offset().y;
        if wheel.replace(offset) != offset {
            cx.stop_propagation();
        }
    })
}

fn perform(desktop: &WeakEntity<Desktop>, act: &Act, row: usize, cx: &mut App) {
    let _ = desktop.update(cx, |app, cx| {
        act(app, row);
        cx.notify();
    });
}

impl RenderOnce for List {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = colors(cx);
        let last = self.rows.saturating_sub(1);
        let state = window.use_keyed_state(self.id.clone(), cx, |window, cx| {
            let scroll = UniformListScrollHandle::new();
            scroll.scroll_to_item(self.at, ScrollStrategy::Center);
            let focus = cx.focus_handle().tab_stop(true);
            let opener = if self.popup && window.last_input_was_keyboard() {
                let opener = window.focused(cx);
                focus.focus(window, cx);
                opener
            } else {
                None
            };
            Keyboard {
                focus,
                scroll,
                bar: Scrollbar::default(),
                at: self.at,
                told: self.at,
                opener,
                wheel: Wheel::default(),
            }
        });
        let (focus, scroll, bar, wheel) = state.update(cx, |keyboard, _| {
            if keyboard.told != self.at {
                keyboard.told = self.at;
                keyboard.at = self.at;
                let scroll = &keyboard.scroll;
                scroll.scroll_to_item(self.at, ScrollStrategy::Nearest);
            }
            keyboard.at = keyboard.at.min(last);
            (
                keyboard.focus.clone(),
                keyboard.scroll.clone(),
                keyboard.bar.clone(),
                keyboard.wheel.clone(),
            )
        });

        let go = Rc::new({
            let (state, desktop, follow) = (state.clone(), self.desktop.clone(), self.follow);
            move |row: usize, cx: &mut App| {
                state.update(cx, |keyboard, cx| {
                    keyboard.at = row;
                    if follow.is_some() {
                        // The app agrees. Scrolling now would move the row away under a click.
                        keyboard.told = row;
                    }
                    cx.notify();
                });
                if let Some(follow) = &follow {
                    perform(&desktop, follow, row, cx);
                }
            }
        });

        let rows = uniform_list("rows", self.rows, {
            let (state, focus, go) = (state.clone(), focus.clone(), go.clone());
            let (desktop, draw) = (self.desktop.clone(), self.draw);
            move |range, window, cx| {
                let at = state.read(cx).at;
                let keyboard = focus.is_focused(window) && window.last_input_was_keyboard();
                range
                    .map(|index| {
                        let active = index == at;
                        let row = desktop.update(cx, |app, cx| draw(app, index, active, cx));
                        let row = row.ok().flatten().unwrap_or_else(|| div().id(index));
                        let go = go.clone();
                        row.role(Role::ListBoxOption)
                            .aria_selected(active)
                            .aria_position_in_set(index + 1)
                            .when(active, |row| row.aria_active_descendant())
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| go(index, cx))
                            .when(active && keyboard, |row| row.relative().child(list_ring(p)))
                    })
                    .collect::<Vec<_>>()
            }
        });

        let base = scroll.0.borrow().base_handle.clone();
        let (desktop, keys) = (self.desktop, self.keys);
        let mut shown = self.shown;
        if self.tall {
            let room = viewport(window).1 * 0.4;
            shown = shown.max((room / self.height) as usize);
        }
        let page = shown.max(2) - 1;
        hold_page(div(), &base, &wheel)
            .id(self.id)
            .track_focus(&focus)
            .role(Role::ListBox)
            .aria_label(self.name)
            .aria_size_of_set(self.rows)
            .relative()
            .w_full()
            .h(px(self.height * self.rows.min(shown) as f32))
            .pr(px(BAR))
            .flex_none()
            .child(rows.size_full().track_scroll(&scroll))
            .child(bar.draw(&base, BAR, p.muted))
            .children(focus::mark(cx))
            .when(
                focus.is_focused(window) && window.last_input_was_keyboard(),
                |list| list.child(list_ring(p)),
            )
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let at = state.read(cx).at;
                let key = event.keystroke.key.as_str();
                let row = match key {
                    "up" => at.saturating_sub(1),
                    "down" => at + 1,
                    "pageup" => at.saturating_sub(page),
                    "pagedown" => at + page,
                    "home" => 0,
                    "end" => last,
                    _ => {
                        // A button within the row has its own use for Enter and Space.
                        if focus.is_focused(window)
                            && let Some((_, act)) = keys.iter().find(|(name, _)| *name == key)
                        {
                            if let Some(opener) = state.read(cx).opener.clone() {
                                opener.focus(window, cx);
                            }
                            perform(&desktop, act, at, cx);
                            cx.stop_propagation();
                        }
                        return;
                    }
                };
                let row = row.min(last);
                focus.focus(window, cx);
                scroll.scroll_to_item(row, ScrollStrategy::Nearest);
                go(row, cx);
                cx.stop_propagation();
            })
    }
}

fn list_ring(p: Palette) -> Div {
    div()
        .absolute()
        .inset_0()
        .rounded(px(6.))
        .border_1()
        .border_color(p.gold)
        .shadow(ring_shadows(p))
}

/// A button for a name that can be longer than there is room. It loses its middle then, because the
/// names of two recordings often differ only at the end.
pub(super) fn named(
    id: impl Into<ElementId>,
    name: &str,
    selected: bool,
    enabled: bool,
    cx: &mut Context<Desktop>,
    action: impl Fn(&mut Desktop) + 'static,
) -> Stateful<Div> {
    let p = colors(cx);
    let ink = if selected { p.on_selected } else { p.text };
    button(id, "", selected, enabled, cx, action)
        .aria_label(name.to_owned())
        .max_w_full()
        .gap(px(0.))
        .child(
            label(name, 13.5, ink)
                .min_w(px(0.))
                .truncate()
                .text_ellipsis_middle(),
        )
}

/// A row of a list that is one such button.
pub(super) fn choice(
    id: impl Into<ElementId>,
    name: &str,
    tip: String,
    selected: bool,
    enabled: bool,
    cx: &mut Context<Desktop>,
    action: impl Fn(&mut Desktop) + 'static,
) -> Stateful<Div> {
    let p = colors(cx);
    let button = named("choice", name, selected, enabled, cx, action)
        .tab_stop(false)
        .w_full()
        .justify_start()
        .tooltip(library_tip(tip, p));
    row()
        .id(id)
        .w_full()
        .h(px(CHOICE))
        .aria_label(name.to_owned())
        .child(button)
}

/// A column that scrolls once it is higher than it may be. All of its rows exist, so Tab gets to
/// each of them, and the column follows.
#[derive(IntoElement)]
pub(super) struct Column {
    id: ElementId,
    height: f32,
    rows: Vec<AnyElement>,
}

pub(super) fn column(id: impl Into<ElementId>, height: f32) -> Column {
    Column {
        id: id.into(),
        height,
        rows: Vec::new(),
    }
}

impl ParentElement for Column {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.rows.extend(elements);
    }
}

#[derive(Default)]
struct Follower {
    scroll: ScrollHandle,
    bar: Scrollbar,
    wheel: Wheel,
    rows: Vec<FocusHandle>,
    focused: Option<usize>,
}

impl RenderOnce for Column {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = colors(cx);
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| Follower::default());
        let (scroll, bar, wheel, handles) = state.update(cx, |follower, cx| {
            let count = self.rows.len();
            follower.rows.resize_with(count, || cx.focus_handle());
            let mut rows = follower.rows.iter();
            let focused = rows.position(|row| row.contains_focused(window, cx));
            // A click must not move the row away before the button is released.
            if follower.focused != focused
                && window.last_input_was_keyboard()
                && let Some(row) = focused
            {
                follower.scroll.scroll_to_item(row);
            }
            follower.focused = focused;
            (
                follower.scroll.clone(),
                follower.bar.clone(),
                follower.wheel.clone(),
                follower.rows.clone(),
            )
        });
        let rows = self
            .rows
            .into_iter()
            .zip(handles)
            .map(|(row, handle)| div().w_full().flex_none().track_focus(&handle).child(row));
        hold_page(div(), &scroll, &wheel)
            .relative()
            .w_full()
            .flex_none()
            .pr(px(BAR))
            .child(
                col()
                    .id(self.id)
                    .w_full()
                    .max_h(px(self.height))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .children(rows),
            )
            .child(bar.draw(&scroll, BAR, p.muted))
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use gpui::{Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext, size};

    /// A list of 40 rows with room for five, and a column below it with room for three, on a page
    /// that scrolls.
    struct Page(Entity<Desktop>, ScrollHandle);

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0.update(cx, |app, cx| {
                begin_frame(Palette::new(app.prefs.appearance), cx);
                let numbers = list("numbers", "Numbers", 40, (20., 5), cx, |_, i, active, _| {
                    let mark = if active { "at" } else { "row" };
                    let text = label(format!("{mark} {i}"), 12., gpui::black());
                    Some(div().id(i).h(px(20.)).child(text))
                });
                let names = (0..40_usize)
                    .map(|i| button(("name", i), format!("name {i}"), false, true, cx, |_| {}));
                div()
                    .id("page")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.1)
                    .child(
                        numbers
                            .at(app.sensor_index)
                            .follow(|app, i| app.sensor_index = i)
                            .on_key("enter", |app, i| app.power_offset = i as f64),
                    )
                    .child(column("names", 130.).children(names))
                    .child(div().h(px(900.)))
            })
        }
    }

    fn page(test: &mut TestAppContext) -> (Entity<Desktop>, VisualTestContext) {
        let (app, window, _) = scrolled_page(test);
        (app, window)
    }

    fn scrolled_page(
        test: &mut TestAppContext,
    ) -> (Entity<Desktop>, VisualTestContext, ScrollHandle) {
        let app = test.new(|_| Desktop::default());
        let (shown, scroll) = (app.clone(), ScrollHandle::new());
        let page = Page(shown.clone(), scroll.clone());
        let (_, window) = test.add_window_view(move |_, cx| {
            cx.observe(&shown, |_, _, cx| cx.notify()).detach();
            page
        });
        window.simulate_resize(size(px(400.), px(400.)));
        test.run_until_parked_with_frame();
        (app, window, scroll)
    }

    fn bounds(window: &mut VisualTestContext, name: &str) -> Option<Bounds<Pixels>> {
        window.update(|window, _| window.debug_bounds(name))
    }

    /// The shell of the desktop, which is not part of this page, handles the key like this.
    fn tab(window: &mut VisualTestContext) {
        window.simulate_keystrokes("tab");
        window.update(|window, cx| window.focus_next(cx));
    }

    #[gpui::test]
    fn the_keyboard_gets_to_rows_that_are_not_drawn_yet(test: &mut TestAppContext) {
        let (app, mut window) = page(test);
        assert!(bounds(&mut window, "at 0").is_some());
        assert!(bounds(&mut window, "row 20").is_none());
        tab(&mut window);
        for (keys, row) in [
            ("down down", 2),
            ("up", 1),
            ("up up", 0),
            ("pagedown", 4),
            ("end", 39),
            ("down", 39),
            ("pageup", 35),
        ] {
            window.simulate_keystrokes(keys);
            test.run_until_parked_with_frame();
            assert_eq!(
                app.read_with(test, |app, _| app.sensor_index),
                row,
                "{keys}"
            );
            let place = bounds(&mut window, &format!("at {row}")).expect(keys);
            assert!(
                place.top() >= px(0.) && place.bottom() <= px(100.),
                "{keys}"
            );
        }
        window.simulate_keystrokes("enter");
        assert_eq!(app.read_with(test, |app, _| app.power_offset), 35.);
    }

    #[gpui::test]
    fn the_keyboard_goes_on_from_a_click_and_from_what_the_app_selects(test: &mut TestAppContext) {
        let (app, mut window) = page(test);
        let third = bounds(&mut window, "row 3").unwrap().center();
        window.simulate_click(third, Modifiers::none());
        window.simulate_keystrokes("down");
        test.run_until_parked_with_frame();
        assert_eq!(app.read_with(test, |app, _| app.sensor_index), 4);
        app.update(test, |app, cx| {
            app.sensor_index = 30;
            cx.notify();
        });
        test.run_until_parked_with_frame();
        assert!(bounds(&mut window, "at 30").is_some());
        window.simulate_keystrokes("down");
        test.run_until_parked_with_frame();
        assert_eq!(app.read_with(test, |app, _| app.sensor_index), 31);
    }

    #[gpui::test]
    fn the_wheel_moves_a_list_or_the_page_but_never_both(test: &mut TestAppContext) {
        let (_, mut window, page) = scrolled_page(test);
        for (name, within) in [("row 1", "row 10"), ("name 1", "name 6")] {
            page.set_offset(Default::default());
            window.update(|window, _| window.refresh());
            test.run_until_parked_with_frame();
            let at = bounds(&mut window, name).unwrap().center();
            window.simulate_scroll(at, gpui::point(px(0.), px(-150.)));
            test.run_until_parked_with_frame();
            assert!(
                bounds(&mut window, within).unwrap().top() < px(230.),
                "{name}"
            );
            assert_eq!(page.offset().y, px(0.), "{name}");
            // The first turn goes to the end of the list, and the second one finds it there.
            for _ in 0..2 {
                window.simulate_scroll(at, gpui::point(px(0.), px(-4000.)));
                test.run_until_parked_with_frame();
            }
            assert!(page.offset().y < px(0.), "{name}");
        }
    }

    #[gpui::test]
    fn tab_passes_the_list_and_a_column_follows_it(test: &mut TestAppContext) {
        let (_, mut window) = page(test);
        for _ in 0..21 {
            tab(&mut window);
            test.run_until_parked_with_frame();
        }
        // The list is the first stop, so this is the twentieth name.
        let place = bounds(&mut window, "name 19").unwrap();
        assert!(
            place.top() >= px(100.) && place.bottom() <= px(230.),
            "{place:?}"
        );
    }
}
