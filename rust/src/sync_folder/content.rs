//! The names of shared files. A name is the kind of a file and the SHA-256 of its content.

use super::{Kind, MAX_RUN_BYTES, MAX_SUMMARY_BYTES, Naming};
use serde::{Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fmt;

/// The length of [`ContentId::short`].
const SHORT_DIGITS: usize = 12;

/// The SHA-256 of a shared file, as `certutil -hashfile <file> SHA256` or `sha256sum` print it.
///
/// Equal files have equal IDs, and a file that was changed no longer fits its name. Anyone can make
/// another file with a name that fits, so an ID does not tell who wrote a file.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentId([u8; 32]);

impl ContentId {
    pub(super) fn of(content: &[u8]) -> Self {
        Self(Sha256::digest(content).into())
    }

    /// The first 12 of the 64 digits, enough to tell files apart on screen.
    pub fn short(self) -> String {
        let mut digits = self.to_string();
        digits.truncate(SHORT_DIGITS);
        digits
    }

    /// Reads the 64 digits as [`fmt::Display`] writes them. In another spelling they are no ID, so
    /// that a content has one name only.
    fn parse(digits: &str) -> Option<Self> {
        let is_digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        let mut id = [0; 32];
        if digits.len() != 2 * id.len() || !digits.bytes().all(is_digit) {
            return None;
        }
        for (index, byte) in id.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&digits[2 * index..][..2], 16).ok()?;
        }
        Some(Self(id))
    }
}

impl fmt::Display for ContentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for ContentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl Serialize for ContentId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl Kind {
    /// What stands before and after the ID.
    fn affixes(self, naming: Naming) -> (&'static str, &'static str) {
        match (naming, self) {
            (Naming::Current, Self::Summary) => ("rustcapx-summary-", ".json"),
            (Naming::Current, Self::FullRun) => ("rustcapx-run-", ".rustcapx.json"),
            (Naming::Previous, Self::Summary) => ("rustcap-summary-", ".json"),
            (Naming::Previous, Self::FullRun) => ("rustcap-run-", ".rustcap.json"),
        }
    }

    pub(super) fn file_name(self, id: ContentId, naming: Naming) -> String {
        let (start, end) = self.affixes(naming);
        format!("{start}{id}{end}")
    }

    pub(super) fn max_bytes(self) -> u64 {
        match self {
            Self::Summary => MAX_SUMMARY_BYTES,
            Self::FullRun => MAX_RUN_BYTES,
        }
    }
}

/// The kind and the ID in a name from a folder. `None` for every name that [`Kind::file_name`] does
/// not give, such as the copies a sync program makes of a conflict.
pub(super) fn parse_name(name: &OsStr, naming: Naming) -> Option<(Kind, ContentId)> {
    let name = name.to_str()?;
    [Kind::Summary, Kind::FullRun].into_iter().find_map(|kind| {
        let (start, end) = kind.affixes(naming);
        let digits = name.strip_prefix(start)?.strip_suffix(end)?;
        Some((kind, ContentId::parse(digits)?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_the_sha_256_of_the_content() {
        // The example of FIPS 180-2.
        let id = ContentId::of(b"abc");
        assert_eq!(
            id.to_string(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(id.short(), "ba7816bf8f01");
        assert_eq!(serde_json::to_value(id).unwrap(), id.to_string());
        assert_ne!(ContentId::of(b"abd"), id);
    }

    #[test]
    fn only_names_of_this_module_are_known() {
        let id = ContentId::of(b"abc");
        for kind in [Kind::Summary, Kind::FullRun] {
            for naming in [Naming::Current, Naming::Previous] {
                let name = kind.file_name(id, naming);
                assert_eq!(
                    parse_name(name.as_ref(), naming),
                    Some((kind, id)),
                    "{name}"
                );
            }
        }
        let digits = id.to_string();
        for name in [
            "notes.txt".to_owned(),
            "rustcapx-run-.rustcapx.json".to_owned(),
            format!("rustcapx-run-{}.rustcapx.json", digits.to_uppercase()),
            format!("rustcapx-run-{}.rustcapx.json", &digits[1..]),
            format!("rustcapx-run-{digits}0.rustcapx.json"),
            format!("rustcapx-run-+{}.rustcapx.json", &digits[1..]),
            format!("rustcapx-run-{digits}.json"),
            format!("rustcapx-run-{digits}.rustcapx.json.tmp"),
            format!("rustcapx-run-{digits} (1).rustcapx.json"),
            format!("rustcapx-run-{digits}.sync-conflict-20261230-041500-ABCDEFG.rustcapx.json"),
            format!("rustcapx-summary-{digits}-JANE-PC.json"),
            format!("~syncthing~rustcapx-run-{digits}.rustcapx.json.tmp"),
            format!("../rustcapx-run-{digits}.rustcapx.json"),
        ] {
            assert_eq!(parse_name(name.as_ref(), Naming::Current), None, "{name}");
            let old = name.replace("rustcapx", "rustcap");
            assert_eq!(parse_name(old.as_ref(), Naming::Previous), None, "{old}");
        }
    }
}
