//! The optional capture snapshot uses the same local inspection as Settings.
//! Only the explicitly listed fields go into a recording. Firmware, adapter
//! IDs, registry keys and free-form inspection notes never leave this module.

use super::{Snapshot, USABLE_MEMORY};
use crate::model::Session;
use std::collections::BTreeSet;

#[cfg(windows)]
pub(crate) fn attach_to_capture(session: &mut Session) -> anyhow::Result<()> {
    let mut drivers = BTreeSet::new();
    // Take the version from the enumerated adapter's own registry entry.
    // An absent or unrecognized value has no fallback to a different GPU.
    let reported = super::native::read(|name, id, key| {
        if super::is_gpu(id)
            && let Some(model) = super::known(name)
            && let Some(key) = video_key(&super::decode(key))
        {
            let version = super::native::text(key, "DriverVersion");
            if valid_version(&version) {
                drivers.insert((model, version));
            }
        }
    });
    merge(session, &super::summarize(&reported), &drivers);
    Ok(())
}

/// Accept only the display adapter form of DISPLAY_DEVICEW.DeviceKey.
/// The suffix is a GUID followed by a four-digit video subkey.
fn video_key(device_key: &str) -> Option<&str> {
    const MACHINE: &str = r"\Registry\Machine\";
    const VIDEO: &str = r"System\CurrentControlSet\Control\Video\";
    if !super::starts_with(device_key, MACHINE) {
        return None;
    }
    let key = &device_key[MACHINE.len()..];
    if !super::starts_with(key, VIDEO) {
        return None;
    }
    let (guid, index) = key[VIDEO.len()..].split_once('\\')?;
    let hex = guid.strip_prefix('{')?.strip_suffix('}')?;
    let correct = hex.len() == 36
        && hex.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
        && index.len() == 4
        && index.bytes().all(|b| b.is_ascii_digit());
    correct.then_some(key)
}

fn valid_version(text: &str) -> bool {
    text.split('.').count() == 4
        && text.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 5
                && part.bytes().all(|b| b.is_ascii_digit())
                && part.parse::<u16>().is_ok()
        })
}

fn label(text: &str) -> bool {
    !text.is_empty() && !text.contains(['\\', '/', ':']) && !text.chars().any(char::is_control)
}

fn merge(session: &mut Session, snapshot: &Snapshot, drivers: &BTreeSet<(String, String)>) {
    if session.cpu.is_empty() && label(&snapshot.cpu) {
        session.cpu.clone_from(&snapshot.cpu);
    }
    let models: Vec<_> = snapshot
        .gpus
        .iter()
        .filter(|s| label(s))
        .map(String::as_str)
        .collect();
    let inventory = models.join(" / ");
    if session.gpu.is_empty() {
        session.gpu.clone_from(&inventory);
    }

    // Keep the familiar text fields intact across native and legacy exports.
    let mut insert = |key: &str, value: String| {
        session
            .metadata
            .entry(key.to_owned())
            .or_insert(value.into());
    };
    if let Some(os) = snapshot.os.as_ref().filter(|s| label(s)) {
        insert("OS", os.clone());
    }
    if let Some(bytes) = snapshot.memory_bytes.filter(|&n| n > 0) {
        let suffix = if snapshot.notes.iter().any(|n| n == USABLE_MEMORY) {
            " usable"
        } else {
            ""
        };
        insert(
            "SystemRam",
            format!("{:.1} GiB{suffix}", bytes as f64 / (1u64 << 30) as f64),
        );
    }
    let versions: Vec<_> = drivers
        .iter()
        .filter(|(name, _)| models.contains(&name.as_str()))
        .map(|(name, version)| {
            if models.len() == 1 && drivers.len() == 1 && session.gpu == inventory {
                version.clone()
            } else {
                format!("{name} ({version})")
            }
        })
        .collect();
    if !versions.is_empty() {
        insert("GPUDriverVersion", versions.join(" / "));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_info::{Reported, summarize};
    use serde_json::json;

    #[test]
    fn driver_lookup_is_confined_to_video_subkeys_and_numeric_versions() {
        let key =
            r"System\CurrentControlSet\Control\Video\{AB12cd34-1234-1234-a2b5-0123456789AB}\0000";
        assert_eq!(video_key(&format!(r"\REGISTRY\Machine\{key}")), Some(key));
        for bad in [
            format!(r"\Registry\User\{key}"),
            format!(r"\Registry\Machine\{key}\more"),
            format!(r"\Registry\Machine\{}", key.replace("Video", "Other")),
            format!(r"\Registry\Machine\{}", key.replace("AB12", "..")),
        ] {
            assert!(video_key(&bad).is_none());
        }
        assert!(valid_version("32.0.15.8129"));
        for invalid in [
            "",
            "1..0.0",
            "1.2.3.65536",
            "1.2.3.4 more",
            "1.2.3.4.5",
            "1.2.3.-1",
        ] {
            assert!(!valid_version(invalid));
        }
    }

    #[test]
    fn capture_metadata_is_limited_to_known_model_and_version_fields() {
        let mut data = Session::default();
        let sample = summarize(&Reported {
            cpu: "  CPU Model  ".into(),
            adapters: vec![
                ("GPU Model".into(), r"PCI\VEN_1234\serial".into()),
                ("Virtual adapter".into(), r"USB\unknown".into()),
            ],
            board_product: "Never record this".into(),
            windows_product: "Windows 10 Pro".into(),
            windows_release: "25H2".into(),
            windows_build: "26200".into(),
            installed_kib: Some(32 << 20),
            ..Reported::default()
        });
        let drivers = BTreeSet::from([("GPU Model".into(), "32.0.15.8129".into())]);
        merge(&mut data, &sample, &drivers);
        assert_eq!(data.cpu, "CPU Model");
        assert_eq!(data.gpu, "GPU Model");
        assert_eq!(
            json!(data.metadata),
            json!({
                "OS":"Windows 11 Pro 25H2 (build 26200)",
                "SystemRam":"32.0 GiB",
                "GPUDriverVersion":"32.0.15.8129",
            })
        );
        assert!(data.warnings.is_empty());
    }

    #[test]
    fn an_unknown_value_never_overwrites_existing_session_information() {
        let mut data = Session {
            cpu: "existing".into(),
            gpu: "chosen".into(),
            ..Default::default()
        };
        data.metadata.insert("OS".into(), json!("original"));
        data.metadata.insert("capture".into(), json!({"pid":17}));
        data.metadata
            .insert("GPUDriverVersion".into(), json!("preserved"));
        let initial = data.clone();
        let sample = Snapshot {
            cpu: "other".into(),
            gpus: vec!["other".into()],
            os: Some("Windows".into()),
            ..Snapshot::default()
        };
        let drivers = BTreeSet::from([("other".into(), "1.2.3.4".into())]);
        merge(&mut data, &sample, &drivers);
        assert_eq!(data, initial);
        let mut empty = Session::default();
        let sample = Snapshot {
            cpu: r"C:\Users\example".into(),
            gpus: vec![r"PCI\VEN_1234".into()],
            os: Some(r"\\host\share".into()),
            ..Snapshot::default()
        };
        merge(&mut empty, &sample, &drivers);
        assert_eq!(empty, Session::default());
    }

    #[test]
    fn multiple_adapters_keep_their_own_drivers_and_memory_fallback_is_labeled() {
        let mut data = Session::default();
        let sample = Snapshot {
            gpus: vec!["A".into(), "B".into(), "C".into()],
            memory_bytes: Some(31 << 30),
            notes: vec![USABLE_MEMORY.into(), "private".into()],
            ..Snapshot::default()
        };
        let drivers = BTreeSet::from([
            ("A".into(), "1.2.3.4".into()),
            ("C".into(), "5.6.7.8".into()),
        ]);
        merge(&mut data, &sample, &drivers);
        assert_eq!(data.gpu, "A / B / C");
        assert_eq!(
            data.metadata["GPUDriverVersion"],
            "A (1.2.3.4) / C (5.6.7.8)"
        );
        assert_eq!(data.metadata["SystemRam"], "31.0 GiB usable");
    }
}
