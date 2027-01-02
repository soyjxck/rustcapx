//! A summary of this computer: CPU, GPUs, memory, mainboard and Windows version. Nothing is read
//! until the user requests an inspection or opts into a capture snapshot. No system settings change.
//!
//! Only the values named in this file and in `gpus` are read. They describe models and sizes, never a
//! single part, the computer or its user. That needs no administrator rights and no other process, service
//! or driver.
//!
//! Features of windows-sys 0.61.2: `Win32_Foundation`, `Win32_Graphics_Gdi`,
//! `Win32_System_Registry`, `Win32_System_SystemInformation`, `Win32_System_Threading`.
//!
//! On other systems [`inspect`] returns an error. The code that interprets the values is compiled
//! there as well, so its tests run everywhere.
#![cfg_attr(not(windows), allow(dead_code))]

use anyhow::Result;
use gpus::Gpu;

#[cfg(all(feature = "desktop", any(windows, test)))]
mod capture;
pub(crate) mod gpus;

#[cfg(all(feature = "desktop", windows))]
pub(crate) use capture::attach_to_capture;

#[cfg(all(feature = "desktop", not(windows)))]
pub(crate) fn attach_to_capture(_: &mut crate::model::Session) -> Result<()> {
    anyhow::bail!("the hardware summary is only available on Windows")
}

/// EnumDisplayDevicesW only lists adapters that can drive a display. This is for the case that the
/// graphics kernel, which knows the others, does not answer.
const HIDDEN_GPUS: &str = "GPUs without display outputs, as in some laptops, are not listed.";

const USABLE_MEMORY: &str =
    "RAM is the part Windows can use. The firmware does not report how much is installed.";

/// The first build of Windows 11.
const WINDOWS_11: u32 = 22_000;

/// What firmware holds in fields the manufacturer did not fill in, without dots. The C# app drops
/// the same texts (`ManufacturerBrandResolver`).
const PLACEHOLDERS: &[&str] = &[
    "to be filled by oem",
    "tobefilledbyoem",
    "default string",
    "oem",
    "system manufacturer",
    "system product name",
    "base board manufacturer",
    "base board product name",
    "none",
    "na",
    "n/a",
    "null",
    "unknown",
    "not applicable",
    "not specified",
    "empty",
    "invalid",
    "xxxx",
    "0",
];

/// What could be read. An empty or missing value is unknown.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// The name the CPU reports.
    pub cpu: String,
    /// The GPU models, each of them once. Those that can drive a display come first.
    pub gpus: Vec<String>,
    /// The installed memory, or the part Windows can use if a note says so.
    pub memory_bytes: Option<u64>,
    /// The hardware threads Windows uses, those of all CPUs together.
    pub logical_cpus: Option<u32>,
    /// Manufacturer and model of the mainboard, in the words of its firmware.
    pub board: Option<String>,
    /// Edition, release and build of Windows.
    pub os: Option<String>,
    /// What is missing or needs an explanation, in sentences for the user.
    pub notes: Vec<String>,
}

/// Reads the summary once. A value Windows does not report stays unknown and is named in the notes,
/// so this only fails on other systems.
#[cfg(windows)]
pub fn inspect() -> Result<Snapshot> {
    Ok(summarize(&native::read(|_, _, _| {})))
}

/// Always fails, because the summary comes from Windows.
#[cfg(not(windows))]
pub fn inspect() -> Result<Snapshot> {
    anyhow::bail!("the hardware summary is only available on Windows")
}

/// The answers of Windows before they are cleaned up. A text that could not be read is empty.
#[derive(Default)]
struct Reported {
    cpu: String,
    /// Name and hardware ID of the display adapters, repeated for every display they can drive.
    adapters: Vec<(String, String)>,
    /// The GPUs that the graphics kernel knows, with or without display outputs.
    gpus: Vec<Gpu>,
    installed_kib: Option<u64>,
    usable_bytes: Option<u64>,
    logical_cpus: Option<u32>,
    board_manufacturer: String,
    board_product: String,
    windows_product: String,
    windows_release: String,
    windows_build: String,
    windows_revision: Option<u32>,
}

fn summarize(reported: &Reported) -> Snapshot {
    let (mut gpus, displays) = split_adapters(&reported.adapters);
    for (name, _) in hidden_gpus(reported) {
        if !gpus.contains(&name) {
            gpus.push(name);
        }
    }
    let installed = reported
        .installed_kib
        .and_then(|kib| kib.checked_mul(1024))
        .filter(|&bytes| bytes > 0);
    let mut snapshot = Snapshot {
        cpu: known(&reported.cpu).unwrap_or_default(),
        gpus,
        memory_bytes: installed.or(reported.usable_bytes),
        logical_cpus: reported.logical_cpus,
        board: board_name(&reported.board_manufacturer, &reported.board_product),
        os: windows_version(reported),
        notes: Vec::new(),
    };

    let unknown: Vec<&str> = [
        ("CPU", snapshot.cpu.is_empty()),
        ("logical CPUs", snapshot.logical_cpus.is_none()),
        ("GPU", snapshot.gpus.is_empty()),
        ("RAM", snapshot.memory_bytes.is_none()),
        ("mainboard", snapshot.board.is_none()),
        ("Windows version", snapshot.os.is_none()),
    ]
    .into_iter()
    .filter_map(|(name, unknown)| unknown.then_some(name))
    .collect();
    if !unknown.is_empty() {
        let unknown = unknown.join(", ");
        snapshot
            .notes
            .push(format!("Not reported by Windows: {unknown}."));
    }
    if !displays.is_empty() {
        let displays = displays.join(", ");
        snapshot.notes.push(format!(
            "Virtual, remote and USB display adapters are left out: {displays}."
        ));
    }
    if reported.gpus.is_empty() {
        snapshot.notes.push(HIDDEN_GPUS.to_owned());
    }
    if installed.is_none() && snapshot.memory_bytes.is_some() {
        snapshot.notes.push(USABLE_MEMORY.to_owned());
    }
    snapshot
}

/// The names of the GPUs and those of the other display adapters, each of them once.
fn split_adapters(adapters: &[(String, String)]) -> (Vec<String>, Vec<String>) {
    let mut gpus: Vec<String> = Vec::new();
    let mut displays: Vec<String> = Vec::new();
    for (name, hardware_id) in adapters {
        let Some(name) = known(name) else {
            continue;
        };
        let names = if is_gpu(hardware_id) {
            &mut gpus
        } else {
            &mut displays
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    (gpus, displays)
}

/// The GPUs that only the graphics kernel lists, such as the card of a laptop whose displays all
/// belong to the processor. The two can name a GPU differently, so its PCI IDs count as well.
fn hidden_gpus(reported: &Reported) -> impl Iterator<Item = (String, &Gpu)> {
    reported.gpus.iter().filter_map(|gpu| {
        let name = known(&gpu.name)?;
        let id = format!("PCI\\VEN_{:04X}&DEV_{:04X}", gpu.vendor, gpu.device);
        let is_listed = reported.adapters.iter().any(|(listed, hardware_id)| {
            starts_with(hardware_id, &id) || known(listed).as_ref() == Some(&name)
        });
        (!is_listed).then_some((name, gpu))
    })
}

/// GPUs are PCI devices or, as part of an ARM chip, known from ACPI. The adapters of virtual,
/// remote and USB displays have other hardware IDs or none.
fn is_gpu(hardware_id: &str) -> bool {
    ["PCI\\", "ACPI\\"]
        .iter()
        .any(|bus| starts_with(hardware_id, bus))
}

/// Manufacturer and model, or the one that is known. Some models already start with the
/// manufacturer, such as "ASRock B650M Pro RS".
fn board_name(manufacturer: &str, product: &str) -> Option<String> {
    match (known(manufacturer), known(product)) {
        (Some(manufacturer), Some(product)) if !starts_with(&product, &manufacturer) => {
            Some(format!("{manufacturer} {product}"))
        }
        (manufacturer, product) => product.or(manufacturer),
    }
}

/// Windows 11 still calls itself "Windows 10" in the registry. Only the build tells them apart, so
/// the version is unknown without it.
fn windows_version(reported: &Reported) -> Option<String> {
    let mut version = known(&reported.windows_product)?;
    let build: u32 = reported.windows_build.trim().parse().ok()?;
    if build >= WINDOWS_11 {
        version = version.replacen("Windows 10", "Windows 11", 1);
    }
    if let Some(release) = known(&reported.windows_release) {
        version = format!("{version} {release}");
    }
    Some(match reported.windows_revision {
        Some(revision) => format!("{version} (build {build}.{revision})"),
        None => format!("{version} (build {build})"),
    })
}

/// The text with single spaces between its words, or `None` if it says nothing. CPUs pad their name
/// with spaces, and firmware texts may contain control characters.
fn known(text: &str) -> Option<String> {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let text = words.join(" ");
    let bare = text.replace('.', "");
    let placeholder = !bare.chars().any(char::is_alphanumeric)
        || PLACEHOLDERS
            .iter()
            .any(|placeholder| bare.eq_ignore_ascii_case(placeholder));
    (!placeholder).then_some(text)
}

fn starts_with(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// Decodes the text before the first NUL.
fn decode(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&unit| unit == 0);
    String::from_utf16_lossy(&buffer[..end.unwrap_or(buffer.len())])
}

#[cfg(windows)]
mod native {
    use super::{Reported, decode, gpus};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::ERROR_SUCCESS,
        Graphics::Gdi::{DISPLAY_DEVICEW, EnumDisplayDevicesW},
        System::{
            Registry::{
                HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
                RegGetValueW,
            },
            SystemInformation::{
                GetPhysicallyInstalledSystemMemory, GlobalMemoryStatusEx, MEMORYSTATUSEX,
            },
            Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount},
        },
    };

    // Windows creates the keys below HARDWARE anew at every start, so they hold no removed parts.
    const CPU: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
    const FIRMWARE: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
    const WINDOWS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

    pub(super) fn read(on_adapter: impl FnMut(&str, &str, &[u16])) -> Reported {
        Reported {
            cpu: text(CPU, "ProcessorNameString"),
            adapters: adapters(on_adapter),
            gpus: gpus::list(),
            installed_kib: installed_kib(),
            usable_bytes: usable_bytes(),
            logical_cpus: logical_cpus(),
            board_manufacturer: text(FIRMWARE, "BaseBoardManufacturer"),
            board_product: text(FIRMWARE, "BaseBoardProduct"),
            windows_product: text(WINDOWS, "ProductName"),
            windows_release: text(WINDOWS, "DisplayVersion"),
            windows_build: text(WINDOWS, "CurrentBuildNumber"),
            windows_revision: number(WINDOWS, "UBR"),
        }
    }

    /// Microsoft documents `DeviceID` as unused, but it holds the hardware ID of the adapter.
    fn adapters(mut on_adapter: impl FnMut(&str, &str, &[u16])) -> Vec<(String, String)> {
        let mut adapters = Vec::new();
        loop {
            let mut device = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            // SAFETY: null asks for the adapters. `device` is writable and holds its size.
            if unsafe { EnumDisplayDevicesW(null(), adapters.len() as u32, &mut device, 0) } == 0 {
                return adapters;
            }
            let name = decode(&device.DeviceString);
            let hardware_id = decode(&device.DeviceID);
            on_adapter(&name, &hardware_id, &device.DeviceKey);
            adapters.push((name, hardware_id));
        }
    }

    /// The size of the memory modules according to the firmware.
    fn installed_kib() -> Option<u64> {
        let mut kib = 0_u64;
        // SAFETY: `kib` is writable.
        let read = unsafe { GetPhysicallyInstalledSystemMemory(&mut kib) } != 0;
        read.then_some(kib)
    }

    /// The installed memory without what firmware and devices reserve.
    fn usable_bytes() -> Option<u64> {
        let mut status = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: `status` is writable and holds its size.
        let read = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
        read.then_some(status.ullTotalPhys)
    }

    fn logical_cpus() -> Option<u32> {
        // SAFETY: takes no pointers.
        let count = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
        (count > 0).then_some(count)
    }

    /// A text of up to 255 characters below HKEY_LOCAL_MACHINE, empty if there is none.
    pub(super) fn text(key: &str, value: &str) -> String {
        let mut buffer = [0_u16; 256];
        if read_value(key, value, RRF_RT_REG_SZ, &mut buffer) {
            decode(&buffer)
        } else {
            String::new()
        }
    }

    fn number(key: &str, value: &str) -> Option<u32> {
        let mut buffer = [0_u16; 2];
        let read = read_value(key, value, RRF_RT_REG_DWORD, &mut buffer);
        read.then(|| u32::from(buffer[0]) | (u32::from(buffer[1]) << 16))
    }

    /// Copies a registry value of the type `kind`. False if it does not exist or does not fit.
    fn read_value(key: &str, value: &str, kind: REG_ROUTINE_FLAGS, buffer: &mut [u16]) -> bool {
        let (key, value) = (wide(key), wide(value));
        let mut size = size_of_val(buffer) as u32;
        // SAFETY: both names end with NUL, and `size` is the size of `buffer` in bytes.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                kind,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        status == ERROR_SUCCESS
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }
}

/// None of these reads anything from the computer they run on.
#[cfg(test)]
mod tests {
    use super::*;

    const GEFORCE: (&str, &str) = ("NVIDIA GeForce RTX 5090", r"PCI\VEN_10DE&DEV_2B85&REV_A1");
    const RADEON: (&str, &str) = ("AMD Radeon(TM) Graphics", r"PCI\VEN_1002&DEV_13C0&REV_C1");

    /// The same GPUs as the graphics kernel lists them.
    fn gpus() -> Vec<Gpu> {
        let gpu = |(name, _): (&str, &str), vendor, device| Gpu {
            name: name.to_owned(),
            vendor,
            device,
            ..Gpu::default()
        };
        vec![gpu(GEFORCE, 0x10de, 0x2b85), gpu(RADEON, 0x1002, 0x13c0)]
    }

    fn adapters(adapters: &[(&str, &str)]) -> Vec<(String, String)> {
        adapters
            .iter()
            .map(|&(name, hardware_id)| (name.to_owned(), hardware_id.to_owned()))
            .collect()
    }

    #[test]
    fn a_complete_report_gives_every_value() {
        let snapshot = summarize(&Reported {
            cpu: "AMD Ryzen 7 9800X3D 8-Core Processor            ".to_owned(),
            adapters: adapters(&[RADEON, RADEON, GEFORCE, GEFORCE]),
            gpus: gpus(),
            installed_kib: Some(64 << 20),
            usable_bytes: Some(67_000_000_000),
            logical_cpus: Some(16),
            board_manufacturer: "ASUSTeK COMPUTER INC.".to_owned(),
            board_product: "ROG STRIX X870E-E GAMING WIFI".to_owned(),
            windows_product: "Windows 10 Pro".to_owned(),
            windows_release: "25H2".to_owned(),
            windows_build: "26200".to_owned(),
            windows_revision: Some(7462),
        });

        assert_eq!(snapshot.cpu, "AMD Ryzen 7 9800X3D 8-Core Processor");
        assert_eq!(
            snapshot.gpus,
            ["AMD Radeon(TM) Graphics", "NVIDIA GeForce RTX 5090"]
        );
        assert_eq!(snapshot.memory_bytes, Some(64 << 30));
        assert_eq!(snapshot.logical_cpus, Some(16));
        assert_eq!(
            snapshot.board.as_deref(),
            Some("ASUSTeK COMPUTER INC. ROG STRIX X870E-E GAMING WIFI")
        );
        assert_eq!(
            snapshot.os.as_deref(),
            Some("Windows 11 Pro 25H2 (build 26200.7462)")
        );
        assert!(snapshot.notes.is_empty());
    }

    #[test]
    fn a_missing_value_stays_unknown_and_is_named() {
        let snapshot = summarize(&Reported::default());

        assert_eq!(snapshot.cpu, "");
        assert!(snapshot.gpus.is_empty());
        assert_eq!(snapshot.memory_bytes, None);
        assert_eq!(snapshot.logical_cpus, None);
        assert_eq!(snapshot.board, None);
        assert_eq!(snapshot.os, None);
        assert_eq!(
            snapshot.notes,
            [
                "Not reported by Windows: CPU, logical CPUs, GPU, RAM, mainboard, Windows version.",
                HIDDEN_GPUS,
            ]
        );
    }

    #[test]
    fn usable_memory_stands_in_for_installed_memory_with_a_note() {
        for installed_kib in [None, Some(0), Some(u64::MAX)] {
            let snapshot = summarize(&Reported {
                installed_kib,
                usable_bytes: Some(34_000_000_000),
                ..Reported::default()
            });
            assert_eq!(snapshot.memory_bytes, Some(34_000_000_000));
            assert!(snapshot.notes.iter().any(|note| note == USABLE_MEMORY));
        }
    }

    #[test]
    fn adapters_without_a_gpu_are_only_named_in_a_note() {
        let snapshot = summarize(&Reported {
            adapters: adapters(&[
                ("Microsoft Remote Display Adapter", ""),
                GEFORCE,
                ("Parsec Virtual Display Adapter", r"Root\Parsec\VDA"),
                ("DisplayLink USB Device", r"USB\VID_17E9&PID_6000"),
                ("Microsoft Remote Display Adapter", ""),
                ("Adreno GPU", r"acpi\VEN_QCOM&DEV_0001"),
                ("  ", r"PCI\VEN_8086&DEV_0001"),
            ]),
            ..Reported::default()
        });

        assert_eq!(snapshot.gpus, ["NVIDIA GeForce RTX 5090", "Adreno GPU"]);
        let note = "Virtual, remote and USB display adapters are left out: \
                    Microsoft Remote Display Adapter, Parsec Virtual Display Adapter, \
                    DisplayLink USB Device.";
        assert!(snapshot.notes.iter().any(|line| line == note));
    }

    #[test]
    fn a_gpu_without_display_outputs_is_listed_behind_the_others() {
        // All displays of this laptop belong to the processor.
        let snapshot = summarize(&Reported {
            adapters: adapters(&[RADEON, RADEON]),
            gpus: gpus(),
            ..Reported::default()
        });
        assert_eq!(
            snapshot.gpus,
            ["AMD Radeon(TM) Graphics", "NVIDIA GeForce RTX 5090"]
        );
        assert!(!snapshot.notes.iter().any(|note| note == HIDDEN_GPUS));
    }

    #[test]
    fn a_gpu_is_listed_once_also_if_windows_has_two_names_for_it() {
        for (adapter, name, [vendor, device]) in [
            (
                ("Intel(R) HD Graphics 620", r"PCI\VEN_8086&DEV_5916&REV_02"),
                "Intel(R) HD Graphics Family",
                [0x8086, 0x5916],
            ),
            // The GPU of an ARM chip has no PCI IDs.
            (
                ("Adreno GPU", r"ACPI\VEN_QCOM&DEV_0001"),
                "Adreno  GPU",
                [0x4d4f_4351, 1],
            ),
        ] {
            let snapshot = summarize(&Reported {
                adapters: adapters(&[adapter]),
                gpus: vec![Gpu {
                    name: name.to_owned(),
                    vendor,
                    device,
                    ..Gpu::default()
                }],
                ..Reported::default()
            });
            assert_eq!(snapshot.gpus, [adapter.0]);
        }
    }

    #[test]
    fn a_board_names_its_manufacturer_once() {
        let cases = [
            ("Dell Inc.", "0KWVT8", Some("Dell Inc. 0KWVT8")),
            ("ASRock", "ASRock B650M Pro RS", Some("ASRock B650M Pro RS")),
            ("ASROCK", "ASRock X870E Taichi", Some("ASRock X870E Taichi")),
            ("To Be Filled By O.E.M.", "B650M-HDV", Some("B650M-HDV")),
            ("LENOVO", "Not Applicable", Some("LENOVO")),
            ("System manufacturer", "System Product Name", None),
            ("", "", None),
        ];
        for (manufacturer, product, expected) in cases {
            assert_eq!(board_name(manufacturer, product).as_deref(), expected);
        }
    }

    #[test]
    fn the_build_tells_windows_11_from_windows_10() {
        let version = |product: &str, release: &str, build: &str, revision| {
            windows_version(&Reported {
                windows_product: product.to_owned(),
                windows_release: release.to_owned(),
                windows_build: build.to_owned(),
                windows_revision: revision,
                ..Reported::default()
            })
        };

        assert_eq!(
            version("Windows 10 Home", "21H2", "22000", Some(194)).as_deref(),
            Some("Windows 11 Home 21H2 (build 22000.194)")
        );
        assert_eq!(
            version("Windows 10 Pro", "22H2", "19045", None).as_deref(),
            Some("Windows 10 Pro 22H2 (build 19045)")
        );
        assert_eq!(
            version("Windows Server 2025 Standard", "", "26100", Some(1742)).as_deref(),
            Some("Windows Server 2025 Standard (build 26100.1742)")
        );
        assert_eq!(version("Windows 10 Pro", "25H2", "", Some(1)), None);
        assert_eq!(version("", "25H2", "26200", Some(1)), None);
    }

    #[test]
    fn names_get_single_spaces_and_lose_control_characters() {
        assert_eq!(
            known("Intel(R) Xeon(R) CPU           E5-2670 0 @ 2.60GHz  ").as_deref(),
            Some("Intel(R) Xeon(R) CPU E5-2670 0 @ 2.60GHz")
        );
        assert_eq!(
            known("\u{1}X870E\tAORUS\r\nPRO\u{7f}").as_deref(),
            Some("X870E AORUS PRO")
        );
    }

    #[test]
    fn placeholders_say_nothing_but_names_may_contain_them() {
        for text in [
            "",
            "   ",
            "...",
            "--",
            "0",
            "N/A",
            "None",
            "Default string",
            "To be filled by O.E.M.",
            "To Be Filled By OEM",
            "Base Board Product Name",
        ] {
            assert_eq!(known(text), None, "{text:?}");
        }
        for text in ["8433", "OEM-B650", "Default string 2"] {
            assert_eq!(known(text).as_deref(), Some(text));
        }
    }

    #[test]
    fn text_ends_at_the_first_nul() {
        assert_eq!(decode(&[0x47, 0x2122, 0, 0x58]), "G™");
        assert_eq!(decode(&[0x47, 0x48]), "GH");
        assert_eq!(decode(&[]), "");
    }

    #[cfg(not(windows))]
    #[test]
    fn other_systems_get_an_error() {
        let error = inspect().unwrap_err().to_string();
        assert_eq!(error, "the hardware summary is only available on Windows");
    }
}
