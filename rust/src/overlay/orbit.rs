//! Moves the HUD by a pixel from time to time, so that text at rest does not burn into an OLED
//! panel.
//!
//! The limits, the standard values and the path are those of the OLED pixel orbit of CapFrameX: row
//! by row across a square, every other row backwards. CapFrameX jumps back to the start after the
//! last place. The HUD returns the way it came instead, so that no move is longer than a pixel.

use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
#[cfg(any(test, all(windows, feature = "desktop")))]
use std::time::Duration;

pub(crate) const INTERVAL_S: RangeInclusive<u32> = 10..=3600;
pub(crate) const RADIUS_PX: RangeInclusive<u32> = 1..=32;

/// It is off until the user turns it on. A setting missing from a file takes its standard value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PixelOrbit {
    pub enabled: bool,
    /// Time between two moves.
    pub interval_s: u32,
    /// The furthest the HUD gets from its place, across and down, in physical pixels.
    pub radius_px: u32,
}

impl Default for PixelOrbit {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_s: 180,
            radius_px: 6,
        }
    }
}

impl PixelOrbit {
    /// The orbit with every value in its range.
    pub fn normalized(self) -> Self {
        Self {
            enabled: self.enabled,
            interval_s: within(self.interval_s, INTERVAL_S),
            radius_px: within(self.radius_px, RADIUS_PX),
        }
    }

    /// How many pixels the HUD is away from its place at a time, across and down. That is never
    /// more than the radius or the `room` there is on the screen, so a HUD as wide as the screen
    /// only moves up and down.
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub fn offset(self, time: Duration, room: [u32; 2]) -> [u32; 2] {
        let [columns, rows] = room.map(|room| u64::from(room.min(self.radius_px)) + 1);
        let last = columns * rows - 1;
        let moves = time.as_secs() / u64::from(self.interval_s);
        // As many moves as there are to the last place lead back to the first one.
        let step = moves % (2 * last).max(1);
        let step = step.min(2 * last - step);
        let (row, column) = (step / columns, step % columns);
        let column = if row % 2 == 1 {
            columns - 1 - column
        } else {
            column
        };
        [column as u32, row as u32]
    }

    /// Time until the next move.
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub fn wait(self, time: Duration) -> Duration {
        let interval = u64::from(self.interval_s);
        let next = (time.as_secs() / interval + 1) * interval;
        Duration::from_secs(next) - time
    }
}

fn within(value: u32, range: RangeInclusive<u32>) -> u32 {
    value.clamp(*range.start(), *range.end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const ROOM: [u32; 2] = [1000, 1000];

    fn orbit(interval_s: u32, radius_px: u32) -> PixelOrbit {
        PixelOrbit {
            enabled: true,
            interval_s,
            radius_px,
        }
    }

    /// Where the HUD is in each of the first intervals.
    fn places(radius_px: u32, room: [u32; 2], count: usize) -> Vec<[u32; 2]> {
        let orbit = orbit(180, radius_px);
        (0..count as u64)
            .map(|step| orbit.offset(Duration::from_secs(180 * step), room))
            .collect()
    }

    #[test]
    fn every_move_is_one_pixel_long_and_stays_inside_the_square() {
        for radius in [1_u32, 2, 6, 7, 32] {
            let count = ((radius + 1) * (radius + 1)) as usize;
            // Long enough to turn around at both ends.
            let places = places(radius, ROOM, 5 * count);
            assert_eq!(places[0], [0, 0]);
            for pair in places.windows(2) {
                let ([x, y], [next_x, next_y]) = (pair[0], pair[1]);
                assert_eq!(x.abs_diff(next_x) + y.abs_diff(next_y), 1, "{pair:?}");
                assert!(next_x <= radius && next_y <= radius, "{pair:?}");
            }
            // Before that, every place comes up once.
            let seen: HashSet<[u32; 2]> = places[..count].iter().copied().collect();
            assert_eq!(seen.len(), count, "{radius}");
        }
    }

    #[test]
    fn the_hud_rests_for_an_interval_and_follows_the_path_of_capframex() {
        let at = |ms: u64| orbit(60, 6).offset(Duration::from_millis(ms), ROOM);
        assert_eq!([at(0), at(59_999)], [[0, 0]; 2]);
        assert_eq!([at(60_000), at(119_999)], [[1, 0]; 2]);
        // The second row begins where the first one ends.
        assert_eq!([at(6 * 60_000), at(7 * 60_000)], [[6, 0], [6, 1]]);
        assert_eq!(at(8 * 60_000), [5, 1]);
    }

    #[test]
    fn the_orbit_only_takes_the_room_there_is() {
        let upright = [0_u32, 1, 2, 3, 2, 1, 0, 1].map(|y| [0, y]);
        assert_eq!(places(6, [0, 3], 8), upright);
        assert_eq!(places(6, [0, 0], 3), [[0, 0]; 3]);
    }

    #[test]
    fn the_next_move_comes_at_the_end_of_the_interval() {
        let wait = |ms| orbit(10, 6).wait(Duration::from_millis(ms));
        assert_eq!(wait(0), Duration::from_secs(10));
        assert_eq!(wait(9_250), Duration::from_millis(750));
        assert_eq!(wait(10_000), Duration::from_secs(10));
    }

    #[test]
    fn the_orbit_is_off_by_default_and_repairs_values_out_of_range() {
        let standard = PixelOrbit::default();
        assert!(!standard.enabled);
        assert_eq!(standard.normalized(), standard);
        assert_eq!(orbit(0, 0).normalized(), orbit(10, 1));
        assert_eq!(orbit(u32::MAX, u32::MAX).normalized(), orbit(3600, 32));
    }
}
