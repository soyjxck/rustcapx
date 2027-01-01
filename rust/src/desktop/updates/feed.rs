//! Select a Windows ZIP and its detached project signature from the same release.
//! "unsigned" in a filename refers only to Windows Authenticode.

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
    pub(super) authenticode: bool,
}

impl Release {
    pub(super) fn download_url(&self) -> String {
        format!(
            "https://github.com/soyjxck/rustcapx/releases/download/{}/{}",
            self.tag,
            filename(&self.version, self.authenticode)
        )
    }

    pub(super) fn signature_url(&self) -> String {
        format!("{}.sig", self.download_url())
    }

    fn checked(
        version: &str,
        authenticode: bool,
        asset: &Asset,
        signature: &Asset,
    ) -> Result<Self> {
        ensure!(
            asset.state.as_deref() == Some("uploaded")
                && signature.state.as_deref() == Some("uploaded"),
            "The latest Windows update has not finished uploading."
        );
        let size = asset
            .size
            .filter(|n| (1..=MAX_SIZE).contains(n))
            .context("The Windows update has an invalid download size.")?;
        ensure!(
            signature.size == Some(64),
            "Expected a 64-byte RustCapX update signature."
        );
        let digest = asset
            .digest
            .as_deref()
            .and_then(|value| value.strip_prefix("sha256:"))
            .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .context("GitHub did not provide a valid SHA-256 digest for the Windows update.")?;
        let release = Self {
            tag: format!("v{version}"),
            version: version.to_owned(),
            authenticode,
            size,
            sha256: digest.to_ascii_lowercase(),
        };
        ensure!(
            asset.browser_download_url.as_deref() == Some(release.download_url().as_str())
                && signature.browser_download_url.as_deref()
                    == Some(release.signature_url().as_str()),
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

fn filename(version: &str, authenticode: bool) -> String {
    let kind = if authenticode { "signed" } else { "unsigned" };
    format!("rustcapx-{version}-x64-{kind}-preview.zip")
}

fn unique_asset<'a>(assets: &'a [Asset], name: &str) -> Result<Option<&'a Asset>> {
    let mut matches = assets.iter().filter(|asset| asset.name == name);
    let first = matches.next();
    ensure!(matches.next().is_none(), "Duplicate Windows update asset.");
    Ok(first)
}

// Windows stores each component of the executable's file version in 16 bits.
pub(super) fn triplet(version: &str) -> Option<[u16; 3]> {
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
    let current = triplet(current).context("Unrecognized installed RustCapX version.")?;
    let entries: Vec<Entry> =
        serde_json::from_slice(bytes).context("Could not read the GitHub release list.")?;
    let mut seen = BTreeSet::new();
    let mut highest = current;
    let mut selected = None;
    for entry in &entries {
        if entry.draft || entry.prerelease {
            continue;
        }
        let Some(version) = entry.tag_name.strip_prefix('v') else {
            continue;
        };
        let Some(number) = triplet(version).filter(|v| *v > current) else {
            continue;
        };
        ensure!(seen.insert(number), "Duplicate RustCapX release tag.");
        // Prefer Authenticode at the same version, but never mix the two packages.
        for authenticode in [true, false] {
            let name = filename(version, authenticode);
            let archive = unique_asset(&entry.assets, &name)?;
            let signature = unique_asset(&entry.assets, &format!("{name}.sig"))?;
            if let (Some(archive), Some(signature)) = (archive, signature)
                && number > highest
            {
                highest = number;
                selected = Some((version, authenticode, archive, signature));
            }
        }
    }
    // Malformed metadata on the selected pair must not trigger a fallback.
    selected
        .map(|(version, authenticode, archive, signature)| {
            Release::checked(version, authenticode, archive, signature)
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn entry(version: &str) -> Value {
        package(version, "unsigned")
    }

    fn package(version: &str, kind: &str) -> Value {
        let name = format!("rustcapx-{version}-x64-{kind}-preview.zip");
        let url =
            format!("https://github.com/soyjxck/rustcapx/releases/download/v{version}/{name}");
        json!({
            "tag_name": format!("v{version}"), "draft": false, "prerelease": false,
            "assets": [{
                "name": name, "state": "uploaded", "size": 123,
                "browser_download_url": url,
                "digest": format!("sha256:{}", "AB".repeat(32))
            }, {
                "name": format!("{name}.sig"), "state": "uploaded", "size": 64,
                "browser_download_url": format!("{url}.sig")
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
        let mut zip_only = entry("0.12.0");
        zip_only["assets"].as_array_mut().unwrap().pop();
        let mut draft = entry("0.13.0");
        draft["draft"] = json!(true);
        let mut preview = entry("0.14.0");
        preview["prerelease"] = json!(true);
        let feed = json!([
            source,
            entry("0.10.1"),
            draft,
            zip_only,
            preview,
            package("0.9.9", "signed")
        ]);
        let update = select(feed).unwrap().unwrap();
        assert_eq!(update.version, "0.10.1");
        assert_eq!(update.tag, "v0.10.1");
        assert_eq!(update.size, 123);
        assert_eq!(update.sha256, "ab".repeat(32));
        assert!(!update.authenticode);
        assert_eq!(
            update.download_url(),
            "https://github.com/soyjxck/rustcapx/releases/download/v0.10.1/rustcapx-0.10.1-x64-unsigned-preview.zip"
        );
        assert_eq!(
            update.signature_url(),
            format!("{}.sig", update.download_url())
        );
    }

    #[test]
    fn requires_a_signature_matching_the_zip_in_the_same_release() {
        for kind in ["signed", "unsigned"] {
            let mut archive_only = package("1.2.3", kind);
            let mut signature_only = package("1.2.4", kind);
            archive_only["assets"].as_array_mut().unwrap().pop();
            signature_only["assets"].as_array_mut().unwrap().remove(0);
            assert_eq!(select(json!([archive_only, signature_only])).unwrap(), None);
        }
        let mut wrong_kind = entry("1.2.3");
        wrong_kind["assets"][1] = package("1.2.3", "signed")["assets"][1].take();
        assert_eq!(select(json!([wrong_kind])).unwrap(), None);
    }

    #[test]
    fn prefers_a_complete_authenticode_pair_even_if_assets_are_out_of_order() {
        let mut both = entry("1.2.3");
        let signed = package("1.2.3", "signed");
        let assets = both["assets"].as_array_mut().unwrap();
        assets.push(signed["assets"][1].clone());
        assets.push(signed["assets"][0].clone());
        let update = select(json!([both])).unwrap().unwrap();
        assert!(update.authenticode);
        assert_eq!(
            update.signature_url(),
            "https://github.com/soyjxck/rustcapx/releases/download/v1.2.3/rustcapx-1.2.3-x64-signed-preview.zip.sig"
        );
        both["assets"][2]["size"] = json!(63);
        assert!(select(json!([both])).is_err());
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
    fn rejects_invalid_signature_metadata_without_falling_back() {
        for (field, value) in [
            ("state", json!("starter")),
            ("size", Value::Null),
            ("size", json!(63)),
            ("size", json!(65)),
            ("browser_download_url", Value::Null),
            (
                "browser_download_url",
                json!("https://example.org/update.zip.sig"),
            ),
            (
                "browser_download_url",
                entry("0.3.0")["assets"][1]["browser_download_url"].clone(),
            ),
        ] {
            let mut bad = entry("0.4.0");
            bad["assets"][1][field] = value;
            assert!(select(json!([entry("0.3.0"), bad])).is_err(), "{field}");
        }
    }

    #[test]
    fn duplicate_tags_archives_or_signatures_are_ambiguous() {
        let release = entry("1.2.3");
        assert!(select(json!([release, release])).is_err());
        for asset in release["assets"].as_array().unwrap() {
            let mut duplicate = release.clone();
            duplicate["assets"]
                .as_array_mut()
                .unwrap()
                .push(asset.clone());
            assert!(select(json!([duplicate])).is_err());
        }
    }
}
