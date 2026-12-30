//! Select a signed Windows preview from the public RustCap releases feed.

use std::collections::BTreeSet;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

const MAX_SIZE: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Release {
    pub(super) version: String,
    pub(super) tag: String,
    pub(super) size: u64,
    pub(super) sha256: String,
}

impl Release {
    pub(super) fn download_url(&self) -> String {
        format!(
            "https://github.com/soyjxck/rustcap/releases/download/{}/{}",
            self.tag,
            filename(&self.version)
        )
    }

    fn checked(version: String, asset: Asset) -> Result<Self> {
        ensure!(
            asset.state.as_deref() == Some("uploaded"),
            "The latest Windows update has not finished uploading."
        );
        let size = asset
            .size
            .filter(|n| (1..=MAX_SIZE).contains(n))
            .context("The Windows update has an invalid download size.")?;
        let digest = asset
            .digest
            .as_deref()
            .and_then(|value| value.strip_prefix("sha256:"))
            .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .context("GitHub did not provide a valid SHA-256 digest for the Windows update.")?;
        let release = Self {
            tag: format!("v{version}"),
            version,
            size,
            sha256: digest.to_ascii_lowercase(),
        };
        ensure!(
            asset.browser_download_url.as_deref() == Some(release.download_url().as_str()),
            "The Windows update has an unexpected download address."
        );
        Ok(release)
    }
}

#[derive(Deserialize)]
struct Entry {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: Option<String>,
    size: Option<u64>,
    digest: Option<String>,
    browser_download_url: Option<String>,
}

fn filename(version: &str) -> String {
    format!("rustcap-{version}-x64-signed-preview.zip")
}

// Windows stores each component of the executable's file version in 16 bits.
fn triplet(version: &str) -> Option<[u16; 3]> {
    let mut parts = version.split('.');
    let mut result = [0; 3];
    for number in &mut result {
        let part = parts.next()?;
        *number = part.parse().ok()?;
        if part != number.to_string() {
            return None;
        }
    }
    parts.next().is_none().then_some(result)
}

pub(super) fn latest(bytes: &[u8], current: &str) -> Result<Option<Release>> {
    let current = triplet(current).context("Unrecognized installed RustCap version.")?;
    let entries: Vec<Entry> =
        serde_json::from_slice(bytes).context("Could not read the GitHub release list.")?;
    let mut seen = BTreeSet::new();
    let mut highest = current;
    let mut selected = None;
    for entry in entries {
        if entry.draft || entry.prerelease {
            continue;
        }
        let Some(version) = entry.tag_name.strip_prefix('v') else {
            continue;
        };
        let Some(number) = triplet(version).filter(|v| *v > current) else {
            continue;
        };
        ensure!(seen.insert(number), "Duplicate RustCap release tag.");
        let name = filename(version);
        let mut matches = entry.assets.into_iter().filter(|asset| asset.name == name);
        let Some(asset) = matches.next() else {
            continue;
        };
        ensure!(matches.next().is_none(), "Duplicate Windows update asset.");
        if number > highest {
            highest = number;
            selected = Some((version.to_owned(), asset));
        }
    }
    // Pick by version first. Bad metadata on the newest signed ZIP must stop the
    // update instead of silently sending the user to an older build.
    selected
        .map(|(version, asset)| Release::checked(version, asset))
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn entry(version: &str) -> Value {
        let name = format!("rustcap-{version}-x64-signed-preview.zip");
        json!({
            "tag_name": format!("v{version}"), "draft": false, "prerelease": false,
            "assets": [{
                "name": name, "state": "uploaded", "size": 123,
                "browser_download_url": format!("https://github.com/soyjxck/rustcap/releases/download/v{version}/{name}"),
                "digest": format!("sha256:{}", "AB".repeat(32))
            }]
        })
    }

    fn select(entries: Value) -> Result<Option<Release>> {
        latest(&serde_json::to_vec(&entries)?, "0.2.0")
    }

    #[test]
    fn picks_highest_numeric_version_in_any_order() {
        let mut source = entry("1.0.0");
        source["assets"] = json!([]);
        let mut unsigned = entry("0.12.0");
        unsigned["assets"][0]["name"] = json!("rustcap-0.12.0-x64-unsigned-preview.zip");
        let mut draft = entry("0.13.0");
        draft["draft"] = json!(true);
        let mut preview = entry("0.14.0");
        preview["prerelease"] = json!(true);
        let feed = json!([
            source,
            entry("0.10.1"),
            draft,
            unsigned,
            preview,
            entry("0.9.9")
        ]);
        let update = select(feed).unwrap().unwrap();
        assert_eq!(update.version, "0.10.1");
        assert_eq!(update.tag, "v0.10.1");
        assert_eq!(update.size, 123);
        assert_eq!(update.sha256, "ab".repeat(32));
        assert_eq!(
            update.download_url(),
            "https://github.com/soyjxck/rustcap/releases/download/v0.10.1/rustcap-0.10.1-x64-signed-preview.zip"
        );
    }

    #[test]
    fn ignores_noncanonical_tags_and_never_downgrades() {
        for version in [
            "0.1.0",
            "0.2.0",
            "1.2",
            "01.2.3",
            "1.+2.3",
            "1.2.3.0",
            "1.2.3-beta",
            "1.2.3/path",
        ] {
            assert_eq!(select(json!([entry(version)])).unwrap(), None);
        }
        assert!(latest(b"[]", "v0.2.0").is_err());
        assert!(latest(b"{}", "0.2.0").is_err());
    }

    #[test]
    fn version_components_must_fit_the_windows_version_resource() {
        assert_eq!(triplet("65535.65535.65535"), Some([u16::MAX; 3]));
        for version in ["65536.0.0", "0.65536.0", "0.2.65536"] {
            assert_eq!(select(json!([entry(version)])).unwrap(), None);
        }
    }

    #[test]
    fn rejects_bad_metadata_without_falling_back() {
        for (field, value) in [
            ("digest", Value::Null),
            ("digest", json!("sha256:abc")),
            ("digest", json!(format!("sha256:{}", "G".repeat(64)))),
            ("digest", json!(format!("sha512:{}", "a".repeat(64)))),
            ("state", json!("starter")),
            (
                "browser_download_url",
                json!("https://example.org/update.zip"),
            ),
            ("size", json!(0)),
            ("size", json!(MAX_SIZE + 1)),
        ] {
            let mut bad = entry("0.4.0");
            bad["assets"][0][field] = value;
            assert!(select(json!([entry("0.3.0"), bad])).is_err(), "{field}");
        }
    }

    #[test]
    fn duplicate_tags_and_duplicate_archives_are_ambiguous() {
        let mut release = entry("1.2.3");
        assert!(select(json!([release, release])).is_err());
        let asset = &release["assets"][0];
        release["assets"] = json!([asset, asset]);
        assert!(select(json!([release])).is_err());
    }
}
