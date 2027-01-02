//! How large the interface is drawn. Ctrl with +, - and 0 changes it as in a browser, and it follows
//! the text size set in Windows. The HUD keeps the size of its own layout.
use super::*;
use gpui::{App, Pixels, Subscription, Window};
use serde::{Deserialize, Serialize};
use std::cell::Cell;

/// The pages still fit into this at 100 %. A window on a small display can be that narrow.
const SMALLEST: (f32, f32) = (740., 440.);

thread_local! {
    /// The factor for every size, and how much of it is the user's own choice in percent.
    static SCALE: Cell<(f32, f32)> = const { Cell::new((1., 100.)) };
}

/// A size in the interface, enlarged as the user chose.
pub(crate) fn px(size: f32) -> Pixels {
    gpui::px(size * SCALE.get().0)
}

/// Width and height of the window in the unit of [`px`].
pub(crate) fn viewport(window: &Window) -> (f32, f32) {
    let size = window.viewport_size();
    let scale = SCALE.get().0;
    (
        f32::from(size.width) / scale,
        f32::from(size.height) / scale,
    )
}

/// The chosen size in percent, always one of [`Self::STEPS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "f64")]
pub(in crate::desktop) struct Zoom(u16);

impl Default for Zoom {
    fn default() -> Self {
        Self(100)
    }
}

impl From<f64> for Zoom {
    /// Takes the nearest step, so that no number in the settings file makes them unreadable.
    fn from(percent: f64) -> Self {
        let nearest = Self::STEPS
            .into_iter()
            .min_by(|a, b| {
                let away = |step: u16| (f64::from(step) - percent).abs();
                away(*a).total_cmp(&away(*b))
            })
            .expect("there are steps");
        Self(nearest)
    }
}

impl Zoom {
    const STEPS: [u16; 8] = [80, 90, 100, 110, 125, 150, 175, 200];

    /// The next larger or smaller step from what is on the screen.
    fn beside(shown: f32, larger: bool) -> Self {
        let mut steps = Self::STEPS.into_iter();
        Self(if larger {
            steps
                .find(|&step| f32::from(step) > shown + 0.5)
                .unwrap_or(200)
        } else {
            steps
                .rfind(|&step| f32::from(step) < shown - 0.5)
                .unwrap_or(80)
        })
    }
}

/// The text size of Windows, which is asked for once and then followed.
struct TextSize {
    factor: f32,
    _changes: Subscription,
}
impl gpui::Global for TextSize {}

fn text_size(cx: &mut App) -> f32 {
    if !cx.has_global::<TextSize>() {
        let changes = cx.on_text_scale_factor_change(|cx| {
            cx.global_mut::<TextSize>().factor = cx.text_scale_factor();
            cx.refresh_windows();
        });
        let factor = cx.text_scale_factor();
        cx.set_global(TextSize {
            factor,
            _changes: changes,
        });
    }
    cx.global::<TextSize>().factor
}

/// The largest factor that leaves the pages enough room in this window.
fn room(window: &Window) -> f32 {
    let size = window.viewport_size();
    (f32::from(size.width) / SMALLEST.0)
        .min(f32::from(size.height) / SMALLEST.1)
        .max(1.)
}

/// Sets the size of everything that is drawn from here on. Belongs at the start of each frame.
pub(in crate::desktop) fn apply_zoom(zoom: Zoom, window: &mut Window, cx: &mut App) {
    let text = text_size(cx);
    // Limit zoom at a full step when possible. Otherwise a smaller step might differ
    // from the clamped value by less than one pixel and appear to have no effect.
    let room = room(window);
    let scale = Zoom::STEPS
        .into_iter()
        .rev()
        .filter(|&step| step <= zoom.0)
        .map(|step| f32::from(step) / 100. * text)
        .find(|&scale| scale <= room)
        .unwrap_or(room);
    SCALE.set((scale, 100. * scale / text));
    // GPUI's own steps, such as gap_2, count in this unit.
    window.set_rem_size(px(16.));
}

impl Desktop {
    /// Draw the interface larger or smaller, in percent.
    pub fn set_interface_size(&mut self, percent: f64) {
        self.prefs.zoom = percent.into();
    }

    /// Handles Ctrl with +, - or 0. False for every other key.
    pub(in crate::desktop) fn zoom_key(&mut self, key: &str, window: &Window) -> bool {
        let (scale, shown) = SCALE.get();
        let zoom = match key {
            // The plus of an English keyboard needs Shift. Nobody presses that to enlarge a page.
            "+" | "=" => Zoom::beside(shown, true),
            "-" => Zoom::beside(shown, false),
            // The zero of a French keyboard needs Shift as well.
            "0" | "à" => Zoom::default(),
            _ => return false,
        };
        self.choose_zoom(zoom);
        let wanted = f32::from(zoom.0) / shown * scale;
        if self.notice.as_ref().is_none_or(|notice| !notice.error) {
            let lang = self.prefs.language;
            self.inform(if wanted > room(window) + 0.005 {
                lang.text("Enlarge the window to make its contents any larger.")
                    .to_owned()
            } else {
                lang.message("Interface size: {} %", [zoom.0.to_string()])
            });
        }
        true
    }

    fn choose_zoom(&mut self, zoom: Zoom) {
        if self.prefs.zoom == zoom {
            return;
        }
        self.prefs.zoom = zoom;
        if self.remember_appearance
            && let Err(error) = self.profile.save_zoom(zoom)
        {
            self.fail(
                error.context(
                    self.prefs
                        .language
                        .text("The size changed for this session. RustCapX could not save it."),
                ),
            );
        }
    }

    /// The same choice for the settings page.
    pub(in crate::desktop) fn zoom_choice(&self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let mut sizes = row()
            .flex_wrap()
            .child(heading(lang.text("Interface size"), p));
        for percent in Zoom::STEPS {
            let zoom = Zoom(percent);
            sizes = sizes.child(choice(
                ("settings-zoom", usize::from(percent)),
                format!("{percent} %"),
                self.prefs.zoom == zoom,
                true,
                cx,
                move |app| app.choose_zoom(zoom),
            ));
        }
        sizes.child(label(
            lang.text("Ctrl with +, - or 0 works on every page. A small window sets a limit."),
            13.,
            p.muted,
        ))
    }
}
