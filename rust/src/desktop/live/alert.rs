//! Tells the player that nothing is being recorded, and why. RustCapX is behind the game then,
//! and its HUD is off, hidden for the recording or gone with its session, which looks just like
//! a recording that starts. So the reason gets a small window of its own.
use super::*;
use crate::{
    overlay::{HudMode, Readout, layered::FloatingHud},
    templates::{self, Template},
};
use serde_json::json;
use std::sync::Arc;

/// As long as a notice in the app.
const SHOWN: Duration = Duration::from_secs(9);
/// What can be read beside a game. The notice in the app has the whole text.
const COLUMNS: usize = 50;
const LINES: usize = 6;

const WIDTH: usize = 380;
const PAD: usize = 14;
const TITLE: usize = 26;
const LINE: usize = 18;

pub(super) struct Alert {
    pub(super) since: Instant,
    pub(super) title: &'static str,
    pub(super) reason: String,
    /// Made when it is first drawn.
    design: Option<Arc<Template>>,
    window: FloatingHud,
}

impl Alert {
    /// Returns an error if the message can no longer be shown.
    fn draw(&mut self, layout: &overlay::Layout, corner: Option<[i32; 2]>) -> Result<()> {
        let design = match &self.design {
            Some(design) => design,
            None => self
                .design
                .insert(Arc::new(template(self.title, &lines(&self.reason))?)),
        };
        self.window.show(
            false,
            layout,
            &Readout::default(),
            Some((design, layout.scale.max(1.))),
            HudMode::Live,
            corner,
        )
    }
}

/// Break the text for the small window.
fn lines(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let full = lines.len() == LINES;
        match lines.last_mut() {
            Some(line) if line.chars().count() + word.chars().count() < COLUMNS => {
                line.push(' ');
                line.push_str(word);
            }
            Some(line) if full => {
                line.push('…');
                break;
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines.join("\n")
}

/// Drawn like a tile design, so it scales, anchors and stays click-through like the HUD.
fn template(title: &str, text: &str) -> Result<Template> {
    let body = text.lines().count() * LINE;
    let height = 2 * PAD + TITLE + body;
    let line = |text: &str, y: usize, height: usize, size: f32, color: &str| {
        json!({
            "type": "text", "text": text, "size": size, "color": color,
            "x": PAD, "y": y, "frameWidth": WIDTH - 2 * PAD, "frameHeight": height,
        })
    };
    let panel = json!({
        "type": "panel", "layout": "canvas", "background": true, "color": "#17191CF2",
        "borderColor": "#FF827BFF", "borderWidth": 1, "radius": 8, "clip": true, "padding": 0,
        "x": 0, "y": 0, "frameWidth": WIDTH, "frameHeight": height,
        "children": [
            line(&format!("RustCapX  ·  {title}"), PAD, TITLE, 16., "#FF827BFF"),
            line(text, PAD + TITLE, body, 13.5, "#F6F7FBFF"),
        ],
    });
    templates::read(
        serde_json::to_vec(&json!({
            "version": 1, "name": "RustCapX",
            "root": {
                "type": "panel", "layout": "canvas", "background": false, "padding": 0,
                "width": WIDTH, "height": height, "children": [panel],
            },
        }))?
        .as_slice(),
    )
}

#[cfg(not(test))]
pub(super) fn play(cue: Cue) {
    crate::desktop::cues::play(cue);
}

// Tests note what would sound and never open the audio device.
#[cfg(test)]
thread_local! {
    pub(super) static PLAYED: std::cell::RefCell<Vec<Cue>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(super) fn play(cue: Cue) {
    PLAYED.with_borrow_mut(|played| played.push(cue));
}

impl Desktop {
    pub(super) fn tell_player(
        &mut self,
        title: &'static str,
        reason: impl Into<String>,
        sounds: bool,
    ) {
        if sounds {
            play(Cue::Failed);
        }
        self.live.alert = Some(Alert {
            since: Instant::now(),
            title: self.prefs.language.text(title),
            reason: reason.into(),
            design: None,
            window: FloatingHud::default(),
        });
    }

    /// Runs with every tick, also while the HUD is off.
    pub(super) fn advance_alert(&mut self) {
        let Some(alert) = &mut self.live.alert else {
            return;
        };
        // No message covers frames that are being measured. It can wait for the end.
        let measuring =
            self.live.active.as_ref().is_some_and(|r| {
                !r.plan.permits_hud() && !r.stopping && r.silence == Silence::Over
            });
        if measuring {
            alert.since = Instant::now();
            alert.window = FloatingHud::default();
            return;
        }
        if alert.since.elapsed() >= SHOWN {
            self.live.alert = None;
            return;
        }
        if cfg!(test) {
            return; // no window, and no look at the programs of this PC
        }
        // In RustCapX itself the notice is enough. Without a program in front there is no
        // player, and opaque mode shows nothing above other windows.
        let Some(pid) = platform::foreground_pid().filter(|_| !self.opaque) else {
            alert.window = FloatingHud::default();
            return;
        };
        // Where the HUD would be. The display that the user chose may be the only one that
        // exclusive fullscreen leaves visible.
        let over_game = if self.live.follow_chosen {
            self.live.follow_display
        } else {
            self.prefs.layout.monitor.is_none()
        };
        let corner = over_game
            .then(|| platform::fullscreen_corner(pid))
            .flatten();
        if alert.draw(&self.prefs.layout, corner).is_err() {
            self.live.alert = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::host::HostHud;

    #[test]
    fn a_long_reason_is_broken_into_a_few_lines_that_all_fit_the_window() {
        let long =
            "game.exe (4711) presented no frame through DXGI or D3D9 within 20.0 s. ".repeat(9);
        let short = lines("Close the open dialog in RustCapX first.");
        assert_eq!(short, "Close the open dialog in RustCapX first.");
        let text = lines(&long);
        assert_eq!(text.lines().count(), LINES);
        assert!(text.ends_with('…'));
        assert!(text.lines().all(|line| line.chars().count() <= COLUMNS + 1));
        // A taller frame around the same text shows any row that was cut off.
        let mut hud = HostHud::default();
        for text in [short, text] {
            let design = template("Nicht aufgezeichnet", &text).unwrap();
            assert!(design.warnings.is_empty(), "{:?}", design.warnings);
            let frame = hud
                .render_at(
                    &overlay::Layout::default(),
                    &Readout::default(),
                    1.,
                    Some((&design, 1.)),
                    HudMode::Live,
                )
                .unwrap();
            let bright = |row: &[u8]| {
                row.as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[0].min(p[1]).min(p[2]) > 150)
                    .count()
            };
            let rows: Vec<_> = frame
                .pixels
                .chunks_exact(4 * frame.width as usize)
                .map(bright)
                .collect();
            let lines = text.lines().count();
            assert!(rows.iter().filter(|count| **count > 20).count() > 5 * lines);
            // The margin below the last line stays free.
            assert!(rows[rows.len() - PAD + 2..].iter().all(|count| *count == 0));
        }
    }
}
