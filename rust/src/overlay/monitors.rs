//! The monitors of this PC, and the one the user chose for the HUD.
//!
//! Windows is asked when the user opens the list in the editor, and at most once per second
//! while the desktop HUD is active. The layered window also needs the primary monitor's physical
//! size and DPI. Tests bring monitors of their own. Nothing here changes a setting.
//!
//! All places are physical pixels of the desktop, which the monitors share. Its origin is the top
//! left corner of the main monitor, so one to the left of that or above it has negative ones.
//!
//! Features of windows-sys 0.61.2: `Win32_Devices_Display`, `Win32_Foundation`,
//! `Win32_Graphics_Gdi`, `Win32_UI_HiDpi`, `Win32_UI_WindowsAndMessaging`. On other systems, there
//! is only the main monitor.

use emath::{Vec2, vec2};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::cmp::Ordering::{Equal, Greater, Less};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the monitors found last pass for the connected ones.
pub(crate) const INTERVAL: Duration = Duration::from_secs(1);
/// The top left corner of the main monitor.
#[cfg(test)]
const MAIN_CORNER: [i32; 2] = [0, 0];

/// More bytes than a device path of Windows can have.
const LONGEST_ID: usize = 512;
/// As many characters as Windows has room for in the name of a monitor.
const LONGEST_NAME: usize = 64;

/// The part of the desktop that one monitor shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stage {
    /// Its top left corner.
    pub corner: [i32; 2],
    pub size: [i32; 2],
    /// Physical pixels per logical one: 1.5 on a monitor set to 150 %.
    pub scale: f32,
}

impl Stage {
    pub fn extent(self) -> Vec2 {
        vec2(self.size[0] as f32, self.size[1] as f32)
    }
}

/// The monitor a user chose, as the settings keep it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Choice {
    /// Its device path, which names the model and the connector.
    id: String,
    /// What it is called while it is not connected.
    pub name: String,
}

impl Choice {
    /// The choice in a form that can be shown, whatever a settings file held. `None` if it names no
    /// monitor.
    pub fn normalized(&self) -> Option<Self> {
        if self.id.is_empty() || self.id.len() > LONGEST_ID {
            return None;
        }
        let name: String = self
            .name
            .chars()
            .filter(|c| !c.is_control())
            .take(LONGEST_NAME)
            .collect();
        let name = match name.trim() {
            "" => "Monitor",
            name => name,
        };
        Some(Self {
            id: self.id.clone(),
            name: name.to_owned(),
        })
    }
}

/// A connected monitor.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Monitor {
    /// What a [`Choice`] knows it by: its device path or, if Windows does not tell that, `device`.
    id: String,
    pub name: String,
    /// What Windows calls its part of the desktop, such as `\\.\DISPLAY2`.
    device: String,
    pub stage: Stage,
    is_main: bool,
}

impl Monitor {
    pub fn choice(&self) -> Choice {
        Choice {
            id: self.id.clone(),
            name: self.name.clone(),
        }
    }

    /// Its name, its resolution and where it is from the main monitor.
    fn line(&self, main: Stage) -> String {
        let [width, height] = self.stage.size;
        let side = side(self.stage, main);
        format!("{}  ·  {width} × {height}  ·  {side}", self.name)
    }
}

/// Where a monitor is from the main one.
fn side(stage: Stage, main: Stage) -> &'static str {
    let [across, down] = [0, 1].map(|axis| {
        let start = stage.corner[axis];
        if start + stage.size[axis] <= main.corner[axis] {
            Less
        } else if start >= main.corner[axis] + main.size[axis] {
            Greater
        } else {
            Equal
        }
    });
    match (across, down) {
        (Equal, Equal) => "main",
        (Less, Equal) => "left",
        (Greater, Equal) => "right",
        (Equal, Less) => "above",
        (Equal, Greater) => "below",
        (Less, Less) => "above left",
        (Greater, Less) => "above right",
        (Less, Greater) => "below left",
        (Greater, Greater) => "below right",
    }
}

/// How far apart the centers of two monitors are, across plus down, in half pixels.
fn distance(a: Stage, b: Stage) -> u32 {
    let center = |stage: Stage, axis: usize| 2 * stage.corner[axis] + stage.size[axis];
    (0..2)
        .map(|axis| center(a, axis).abs_diff(center(b, axis)))
        .sum()
}

/// The model in a device path such as `\\?\DISPLAY#DELA0F5#5&2b2e5d8&0&UID4353#{…}`.
fn model(id: &str) -> Option<&str> {
    id.split('#').nth(1).filter(|model| !model.is_empty())
}

/// The connected monitors, as they were found last.
#[derive(Clone, Debug, Default)]
pub(crate) struct Monitors {
    list: Arc<[Monitor]>,
    time: Option<Instant>,
}

// Both GPUI controls and the native window run on the same UI thread.
thread_local! {
    static CACHE: RefCell<Monitors> = RefCell::default();
}

impl Monitors {
    /// What is known already, without looking for any. Empty until someone does.
    pub fn known() -> Self {
        CACHE.with_borrow(Clone::clone)
    }

    /// For the list in the editor.
    pub fn look() -> Self {
        Self::refreshed(Instant::now(), |_| connected(&[]))
    }

    /// For the HUD. As long as every monitor stays where it is, this does not ask for their names.
    /// That takes Windows longer, and a game may be running.
    pub fn watch() -> Self {
        Self::refreshed(Instant::now(), connected)
    }

    fn refreshed(now: Instant, search: impl FnOnce(&[Monitor]) -> Vec<Monitor>) -> Self {
        let known = Self::known();
        if known
            .time
            .is_some_and(|time| now.saturating_duration_since(time) < INTERVAL)
        {
            return known;
        }
        let monitors = Self {
            list: search(&known.list).into(),
            time: Some(now),
        };
        CACHE.with_borrow_mut(|cache| *cache = monitors.clone());
        monitors
    }

    /// The monitor a choice stands for.
    ///
    /// On another connector, or behind another graphics card, a monitor has another path. So if
    /// none has the path, the only one of the same model counts.
    pub fn find(&self, choice: &Choice) -> Option<&Monitor> {
        let same = self
            .list
            .iter()
            .find(|monitor| monitor.id.eq_ignore_ascii_case(&choice.id));
        same.or_else(|| {
            let wanted = model(&choice.id)?;
            let is_alike = |monitor: &&Monitor| {
                model(&monitor.id).is_some_and(|model| model.eq_ignore_ascii_case(wanted))
            };
            let mut alike = self.list.iter().filter(is_alike);
            alike.next().filter(|_| alike.next().is_none())
        })
    }

    /// Whether a chosen monitor is not connected. As long as nobody has looked, it counts as
    /// connected.
    pub fn lacks(&self, choice: &Choice) -> bool {
        !self.list.is_empty() && self.find(choice).is_none()
    }

    /// The monitor a HUD belongs on: the chosen one or, while that is not connected, the main one.
    pub fn home(&self, choice: Option<&Choice>) -> Option<&Monitor> {
        choice
            .and_then(|choice| self.find(choice))
            .or_else(|| self.main())
    }

    /// Use a temporary desktop coordinate only while the target actually
    /// fills that monitor. A stale coordinate never changes the saved choice.
    #[cfg(any(windows, test))]
    pub fn for_target(
        &self,
        choice: Option<&Choice>,
        corner: Option<[i32; 2]>,
    ) -> Option<&Monitor> {
        corner
            .and_then(|point| self.list.iter().find(|m| m.stage.corner == point))
            .or_else(|| self.home(choice))
    }

    fn main(&self) -> Option<&Monitor> {
        self.list.iter().find(|monitor| monitor.is_main)
    }

    /// Every monitor with a line of text to choose it by, the main one first and then by their
    /// distance from it. No two lines are the same.
    pub fn lines(&self) -> Vec<(String, &Monitor)> {
        let Some(main) = self.main().or(self.list.first()) else {
            return Vec::new();
        };
        let mut monitors: Vec<&Monitor> = self.list.iter().collect();
        monitors.sort_by_key(|monitor| distance(monitor.stage, main.stage));
        let lines: Vec<String> = monitors
            .iter()
            .map(|monitor| monitor.line(main.stage))
            .collect();
        let numbered = monitors.into_iter().enumerate().map(|(index, monitor)| {
            let line = &lines[index];
            let count = |lines: &[String]| lines.iter().filter(|other| *other == line).count();
            let text = if count(&lines) > 1 {
                format!("{line} {}", count(&lines[..=index]))
            } else {
                line.clone()
            };
            (text, monitor)
        });
        numbered.collect()
    }
}

/// The connected monitors. Those in `known` keep their names if nothing about the desktop changed.
#[cfg(all(windows, not(test)))]
fn connected(known: &[Monitor]) -> Vec<Monitor> {
    native::connected(known)
}

#[cfg(test)]
fn connected(_: &[Monitor]) -> Vec<Monitor> {
    simulated::connected()
}

#[cfg(not(any(windows, test)))]
fn connected(_: &[Monitor]) -> Vec<Monitor> {
    Vec::new()
}

/// Whether the desktop is still the one in `known`, whose names can stay then. A monitor without a
/// device path is asked for it again: Windows may just have been busy with a change.
#[cfg(any(windows, test))]
fn is_unchanged(known: &[Monitor], found: &[Monitor]) -> bool {
    known.len() == found.len()
        && known.iter().zip(found).all(|(old, new)| {
            old.id != old.device
                && old.device == new.device
                && old.stage == new.stage
                && old.is_main == new.is_main
        })
}

/// What to call a monitor whose own name Windows does not tell.
#[cfg(any(windows, test))]
fn name_of(device: &str) -> String {
    match device.rsplit("DISPLAY").next() {
        Some(number) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => {
            format!("Monitor {number}")
        }
        _ => "Monitor".to_owned(),
    }
}

/// The text before the first NUL.
#[cfg(any(windows, test))]
fn decode(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&unit| unit == 0);
    let text = String::from_utf16_lossy(&buffer[..end.unwrap_or(buffer.len())]);
    text.trim().to_owned()
}

/// The calls into Windows. They only read.
#[cfg(all(windows, not(test)))]
mod native {
    use super::{Monitor, Stage, decode, is_unchanged, name_of};
    use std::{
        collections::HashMap,
        ptr::{null, null_mut},
    };
    use windows_sys::{
        Win32::{
            Devices::Display::{
                DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
                DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO,
                DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
                DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
                QueryDisplayConfig,
            },
            Foundation::{ERROR_SUCCESS, LPARAM, RECT, TRUE},
            Graphics::Gdi::{
                EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
            },
            UI::{
                HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
                WindowsAndMessaging::MONITORINFOF_PRIMARY,
            },
        },
        core::BOOL,
    };

    /// The resolution at which Windows shows everything at 100 %.
    const STANDARD_DPI: u32 = 96;

    pub(super) fn connected(known: &[Monitor]) -> Vec<Monitor> {
        let mut monitors: Vec<Monitor> = all_handles().into_iter().filter_map(outline).collect();
        if is_unchanged(known, &monitors) {
            return known.to_vec();
        }
        let labels = labels();
        for monitor in &mut monitors {
            if let Some((path, name)) = labels.get(&monitor.device) {
                monitor.id.clone_from(path);
                if !name.is_empty() {
                    monitor.name.clone_from(name);
                }
            }
        }
        monitors
    }

    fn all_handles() -> Vec<HMONITOR> {
        let mut handles: Vec<HMONITOR> = Vec::new();
        // SAFETY: `add_handle` only runs during this call, and nothing else uses `handles`
        // meanwhile. Without a device context and a rectangle, the whole desktop counts.
        unsafe {
            let handles = (&raw mut handles) as LPARAM;
            EnumDisplayMonitors(null_mut(), null(), Some(add_handle), handles);
        }
        handles
    }

    unsafe extern "system" fn add_handle(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        handles: LPARAM,
    ) -> BOOL {
        // SAFETY: `all_handles` passes a pointer to its vector.
        let handles = unsafe { &mut *(handles as *mut Vec<HMONITOR>) };
        handles.push(monitor);
        TRUE
    }

    /// A monitor without a name and a path of its own. `None` if it has just been disconnected.
    fn outline(monitor: HMONITOR) -> Option<Monitor> {
        let mut info = MONITORINFOEXW {
            monitorInfo: MONITORINFO {
                cbSize: size_of::<MONITORINFOEXW>() as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: `info` is writable, and its size says that it has room for the device, too.
        if unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()) } == 0 {
            return None;
        }
        let RECT {
            left,
            top,
            right,
            bottom,
        } = info.monitorInfo.rcMonitor;
        if right <= left || bottom <= top {
            return None;
        }

        let (mut dpi, mut same) = (0, 0);
        // SAFETY: both numbers are writable. Windows tells the same one for each axis.
        let result = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same) };
        if result < 0 || dpi == 0 {
            dpi = STANDARD_DPI;
        }

        let device = decode(&info.szDevice);
        Some(Monitor {
            id: device.clone(),
            name: name_of(&device),
            stage: Stage {
                corner: [left, top],
                size: [right - left, bottom - top],
                scale: dpi as f32 / STANDARD_DPI as f32,
            },
            is_main: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            device,
        })
    }

    /// The device path and the name of the monitor that shows each part of the desktop. Empty if
    /// Windows does not tell, as in a remote session.
    fn labels() -> HashMap<String, (String, String)> {
        let mut labels = HashMap::new();
        for path in active_paths() {
            let (from, to) = (path.sourceInfo, path.targetInfo);
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: from.adapterId,
                    id: from.id,
                },
                ..Default::default()
            };
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: to.adapterId,
                    id: to.id,
                },
                ..Default::default()
            };
            // SAFETY: both are writable, and their headers hold their type and size.
            let is_known = unsafe {
                DisplayConfigGetDeviceInfo((&raw mut source).cast()) == 0
                    && DisplayConfigGetDeviceInfo((&raw mut target).cast()) == 0
            };
            let path = decode(&target.monitorDevicePath);
            if !is_known || path.is_empty() {
                continue;
            }
            let mut name = decode(&target.monitorFriendlyDeviceName);
            if name.is_empty() && is_built_in(&target) {
                name = "Built-in display".to_owned();
            }
            // Of monitors that show the same, the first one stands for all.
            labels
                .entry(decode(&source.viewGdiDeviceName))
                .or_insert((path, name));
        }
        labels
    }

    fn is_built_in(target: &DISPLAYCONFIG_TARGET_DEVICE_NAME) -> bool {
        matches!(
            target.outputTechnology,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
        )
    }

    /// Which monitor shows which part of the desktop. Empty after an error, also if the monitors
    /// changed between the two calls.
    fn active_paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
        let (mut path_count, mut mode_count) = (0, 0);
        // SAFETY: both numbers are writable.
        let result = unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        };
        if result != ERROR_SUCCESS {
            return Vec::new();
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        // SAFETY: the numbers are the lengths of the two vectors. The topology is only for requests
        // to the database.
        let result = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                null_mut(),
            )
        };
        if result != ERROR_SUCCESS {
            return Vec::new();
        }
        paths.truncate(path_count as usize);
        paths
    }
}

/// Monitors for tests, which never ask Windows for those of the PC they run on.
#[cfg(test)]
pub(crate) mod simulated {
    use super::{CACHE, MAIN_CORNER, Monitor, RefCell, Stage};

    /// A monitor of a model with this name. The one in the corner of the desktop is the main one.
    pub fn monitor(name: &str, corner: [i32; 2], size: [i32; 2], scale: f32) -> Monitor {
        let model = name.replace(' ', "");
        Monitor {
            id: format!(r"\\?\DISPLAY#{model}#5&1&0&UID1#{{e6f07b5f}}"),
            name: name.to_owned(),
            device: format!(r"\\.\{model}"),
            stage: Stage {
                corner,
                size,
                scale,
            },
            is_main: corner == MAIN_CORNER,
        }
    }

    thread_local! {
        static SCREENS: RefCell<Vec<Monitor>> = const { RefCell::new(Vec::new()) };
    }

    /// Connects these monitors and disconnects all others.
    pub fn connect(monitors: &[Monitor]) {
        SCREENS.with_borrow_mut(|screens| *screens = monitors.to_vec());
        CACHE.with_borrow_mut(|cache| *cache = Default::default());
    }

    pub fn connected() -> Vec<Monitor> {
        SCREENS.with_borrow(Clone::clone)
    }
}

#[cfg(test)]
mod tests {
    use super::simulated::{connect, monitor};
    use super::*;

    fn main_one() -> Monitor {
        monitor("Main", [0, 0], [2560, 1440], 1.0)
    }

    fn found(monitors: &[Monitor]) -> Monitors {
        Monitors {
            list: monitors.into(),
            time: Some(Instant::now()),
        }
    }

    #[test]
    fn following_a_borderless_target_falls_back_to_the_saved_monitor() {
        let main = main_one();
        let left = monitor("Left", [-3840, 0], [3840, 2160], 1.5);
        let screens = found(&[left.clone(), main.clone()]);
        let saved = left.choice();
        assert_eq!(screens.for_target(Some(&saved), Some([0, 0])), Some(&main));
        assert_eq!(screens.for_target(Some(&saved), None), Some(&left));
        assert_eq!(
            screens.for_target(Some(&saved), Some([900, 16])),
            Some(&left)
        );
        assert_eq!(
            found(std::slice::from_ref(&main)).for_target(Some(&saved), Some([-3840, 0])),
            Some(&main)
        );
        assert!(found(&[]).for_target(Some(&saved), Some([0, 0])).is_none());
    }

    /// The same model at another connector.
    fn twin(monitor: &Monitor, uid: u32, corner: [i32; 2]) -> Monitor {
        let mut twin = monitor.clone();
        twin.id = monitor.id.replace("UID1", &format!("UID{uid}"));
        twin.device = format!("{}{uid}", monitor.device);
        twin.stage.corner = corner;
        twin.is_main = corner == MAIN_CORNER;
        twin
    }

    #[test]
    fn a_choice_survives_the_settings_file_and_finds_its_monitor_again() {
        let other = monitor("LG ULTRAGEAR", [-2560, -100], [2560, 1440], 1.25);
        let text = serde_json::to_string(&other.choice()).unwrap();
        let choice: Choice = serde_json::from_str(&text).unwrap();
        assert_eq!(choice, other.choice());
        assert_eq!(choice.normalized(), Some(choice.clone()));

        let monitors = found(&[main_one(), other.clone()]);
        assert_eq!(monitors.find(&choice), Some(&other));
        assert_eq!(monitors.home(Some(&choice)), Some(&other));
        // Windows does not promise the case of a path.
        let choice = Choice {
            id: choice.id.to_lowercase(),
            ..choice
        };
        assert_eq!(monitors.find(&choice), Some(&other));
    }

    #[test]
    fn without_a_choice_or_its_monitor_the_hud_belongs_on_the_main_one() {
        let other = monitor("Other", [2560, 0], [1920, 1080], 1.0);
        let choice = other.choice();
        // Windows lists the monitors in any order.
        let both = found(&[other, main_one()]);
        assert_eq!(both.home(None), Some(&main_one()));
        assert!(!both.lacks(&choice));

        let one = found(&[main_one()]);
        assert_eq!(one.home(Some(&choice)), Some(&main_one()));
        assert!(one.lacks(&choice));

        // Nobody has looked yet, or Windows did not tell.
        let none = Monitors::default();
        assert_eq!(none.home(Some(&choice)), None);
        assert!(!none.lacks(&choice) && none.lines().is_empty());
    }

    #[test]
    fn a_monitor_at_another_connector_is_known_by_its_model_unless_there_are_two() {
        let chosen = monitor("Other", [2560, 0], [1920, 1080], 1.0);
        let choice = chosen.choice();
        let moved = twin(&chosen, 7, [-1920, 0]);
        let monitors = found(&[main_one(), moved.clone()]);
        assert_eq!(monitors.find(&choice), Some(&moved));

        let second = twin(&chosen, 8, [2560, 0]);
        let twins = found(&[main_one(), moved.clone(), second.clone()]);
        assert_eq!(twins.find(&choice), None);
        // Each of them can still be chosen.
        assert_eq!(twins.find(&moved.choice()), Some(&moved));
        assert_eq!(twins.find(&second.choice()), Some(&second));

        // The outputs of a remote session have no paths and so no models.
        let mut remote = main_one();
        remote.id = r"\\.\DISPLAY1".to_owned();
        let choice = Choice {
            id: r"\\.\DISPLAY2".to_owned(),
            ..Default::default()
        };
        assert_eq!(found(&[remote]).find(&choice), None);
    }

    #[test]
    fn damaged_choices_are_repaired_or_dropped() {
        let read = |text: &str| {
            let choice: Choice = serde_json::from_str(text).unwrap();
            choice.normalized()
        };
        assert_eq!(read("{}"), None);
        assert_eq!(read(r#"{ "name": "No path" }"#), None);
        let long = "x".repeat(LONGEST_ID + 1);
        assert_eq!(read(&format!(r#"{{ "id": "{long}" }}"#)), None);

        let choice = read(r#"{ "id": "a#b#c" }"#).unwrap();
        assert_eq!(choice.name, "Monitor");
        let name = format!("  Two\\nlines{}", "x".repeat(200));
        let choice = read(&format!(r#"{{ "id": "a#b#c", "name": "{name}" }}"#)).unwrap();
        assert!(choice.name.starts_with("Twolinesx"));
        assert!(choice.name.chars().count() <= LONGEST_NAME);
        assert_eq!(choice.normalized(), Some(choice.clone()));
    }

    #[test]
    fn every_monitor_gets_a_line_of_its_own_with_its_side() {
        let texts = |monitors: &[Monitor]| -> Vec<String> {
            let monitors = found(monitors);
            monitors.lines().into_iter().map(|(text, _)| text).collect()
        };
        let small = |corner| monitor("Small", corner, [1920, 1080], 1.0);
        let two = texts(&[small([-1920, 0]), main_one()]);
        assert_eq!(two[0], "Main  ·  2560 × 1440  ·  main");
        assert_eq!(two[1], "Small  ·  1920 × 1080  ·  left");
        for (corner, side) in [
            ([2560, 1000], "right"),
            ([300, -1080], "above"),
            ([-700, 1440], "below"),
            ([-1920, -1080], "above left"),
            ([2560, -1080], "above right"),
            ([-1920, 1440], "below left"),
            ([2560, 1440], "below right"),
        ] {
            let texts = texts(&[main_one(), small(corner)]);
            assert_eq!(texts[1], format!("Small  ·  1920 × 1080  ·  {side}"));
        }

        // Three of a kind in a row. The nearest to the main one comes first.
        let far = twin(&main_one(), 3, [5120, 0]);
        let near = twin(&main_one(), 2, [2560, 0]);
        let monitors = found(&[far.clone(), near.clone(), main_one()]);
        let lines = monitors.lines();
        let monitors: Vec<&Monitor> = lines.iter().map(|(_, monitor)| *monitor).collect();
        assert_eq!(monitors, [&main_one(), &near, &far]);
        assert_eq!(lines[1].0, "Main  ·  2560 × 1440  ·  right 1");
        assert_eq!(lines[2].0, "Main  ·  2560 × 1440  ·  right 2");
    }

    #[test]
    fn monitors_are_looked_for_once_per_second_and_only_on_request() {
        let other = monitor("Other", [2560, 0], [1920, 1080], 1.0);
        connect(&[main_one(), other]);
        assert!(Monitors::known().list.is_empty());
        assert_eq!(Monitors::look().list.len(), 2);
        let start = Monitors::known().time.unwrap();
        let before = start + Duration::from_millis(999);
        let still_cached = Monitors::refreshed(before, |_| panic!("refreshed too soon"));
        assert_eq!(still_cached.list.len(), 2);
        assert_eq!(Monitors::known().list.len(), 2);
        let refreshed = Monitors::refreshed(start + INTERVAL, |_| vec![main_one()]);
        assert_eq!(refreshed.list.len(), 1);
        assert_eq!(Monitors::known().list.len(), 1);
        assert_eq!(Monitors::watch().list.len(), 1);
    }

    #[test]
    fn the_target_returns_when_reconnected_without_switching_the_saved_choice() {
        let other = monitor("Other", [-1920, 0], [1920, 1080], 1.25);
        let choice = other.choice();
        connect(&[main_one(), other.clone()]);
        let monitors = Monitors::watch();
        assert_eq!(monitors.home(Some(&choice)), Some(&other));
        let start = monitors.time.unwrap();
        let single = Monitors::refreshed(start + INTERVAL, |_| vec![main_one()]);
        assert_eq!(single.home(Some(&choice)), Some(&main_one()));
        assert!(single.lacks(&choice));
        let both = Monitors::refreshed(start + INTERVAL * 2, connected);
        assert_eq!(both.home(Some(&choice)), Some(&other));
        assert_eq!(both.home(None), Some(&main_one()));
        assert!(!both.lacks(&choice));
    }

    #[test]
    fn names_are_kept_until_something_about_the_desktop_changes() {
        let other = monitor("Other", [2560, 0], [1920, 1080], 1.0);
        let known = [main_one(), other];
        // At first, a monitor is found without its own name and path.
        let outline = |monitor: &Monitor| Monitor {
            id: monitor.device.clone(),
            name: String::new(),
            ..monitor.clone()
        };
        let found = known.each_ref().map(outline);
        assert!(is_unchanged(&known, &found));
        assert!(!is_unchanged(&[], &found) && !is_unchanged(&known, &found[..1]));
        // Without a path, the next look asks again.
        assert!(!is_unchanged(&found, &found));

        let changes: [fn(&mut Monitor); 5] = [
            |monitor| monitor.stage.corner[1] = -40,
            |monitor| monitor.stage.size = [1280, 720],
            |monitor| monitor.stage.scale = 1.25,
            |monitor| monitor.device.push('5'),
            |monitor| monitor.is_main = true,
        ];
        for (index, change) in changes.into_iter().enumerate() {
            let mut found = found.clone();
            change(&mut found[1]);
            assert!(!is_unchanged(&known, &found), "{index}");
        }
    }

    #[test]
    fn text_of_windows_ends_at_the_first_nul() {
        assert_eq!(decode(&[0x47, 0x2122, 0x20, 0, 0x58]), "G™");
        assert_eq!(decode(&[0x47, 0x48]), "GH");
        assert_eq!(decode(&[0; 4]), "");
        assert_eq!(name_of(r"\\.\DISPLAY12"), "Monitor 12");
        for device in [r"\\.\DISPLAY", "WinDisc", ""] {
            assert_eq!(name_of(device), "Monitor");
        }
    }
}
