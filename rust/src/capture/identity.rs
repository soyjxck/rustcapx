//! Identify the inspected image without launching it, loading it or reopening its path.

use sha2::{Digest, Sha256};

#[derive(Default)]
pub(super) struct Identity {
    pub(super) version: Option<String>,
    pub(super) sha256: Option<String>,
}

impl Identity {
    pub(super) fn from_image(image: &[u8], length: Option<u64>) -> Self {
        if length != Some(image.len() as u64) {
            return Self::default();
        }
        Self {
            version: file_version(image).or_else(|| built_version(image)),
            sha256: Some(format!("{:x}", Sha256::digest(image))),
        }
    }
}

fn word(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*bytes.get(offset..)?.first_chunk()?))
}

fn dword(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(offset..)?.first_chunk()?))
}

/// The data directories of a PE file with the exported names and with the resources.
const EXPORTS: usize = 0;
const RESOURCES: usize = 2;

/// Locate a directory by its entry among the data directories, regardless of section name.
fn directory(image: &[u8], index: usize) -> Option<(u32, &[u8])> {
    image.strip_prefix(b"MZ")?;
    let nt = image.get(dword(image, 0x3c)? as usize..)?;
    nt.strip_prefix(b"PE\0\0")?;
    let count = usize::from(word(nt, 6)?);
    if !(1..=96).contains(&count) {
        return None;
    }
    let size = usize::from(word(nt, 20)?);
    let optional = nt.get(24..24 + size)?;
    let directories = match word(optional, 0)? {
        0x10b => 96,  // PE32
        0x20b => 112, // PE32+
        _ => return None,
    };
    if dword(optional, directories - 4)? as usize <= index {
        return None;
    }
    let rva = dword(optional, directories + 8 * index)?;
    if rva == 0 {
        return None;
    }
    let length = dword(optional, directories + 8 * index + 4)? as usize;
    let sections = nt.get(24 + size..)?.get(..count * 40)?;
    let data = sections.as_chunks::<40>().0.iter().find_map(|section| {
        let offset = rva.checked_sub(dword(section, 12)?)? as usize;
        let raw = image.get(dword(section, 20)? as usize..)?;
        let raw = raw.get(..dword(section, 16)? as usize)?;
        raw.get(offset..)?.get(..length)
    })?;
    Some((rva, data))
}

/// Follow one numeric resource ID (or the first language). Offsets are relative to
/// the root. Traverse exactly three levels, even if an entry points back to itself.
fn entry(root: &[u8], at: usize, id: Option<u32>, directory: bool) -> Option<usize> {
    const DIRECTORY: u32 = 1 << 31;
    let table = root.get(at..)?;
    let named = usize::from(word(table, 12)?);
    let ids = usize::from(word(table, 14)?);
    let entries = table.get(16 + 8 * named..)?.get(..8 * ids)?;
    let item = entries
        .as_chunks::<8>()
        .0
        .iter()
        .find(|item| id.is_none_or(|key| dword(*item, 0) == Some(key)))?;
    let target = dword(item, 4)?;
    ((target & DIRECTORY != 0) == directory).then_some((target & !DIRECTORY) as usize)
}

/// PresentMon has no version resource. But every release was linked as `PresentMon-2.6.1-x64.exe`,
/// also the builds of CapFrameX, and the linker keeps this name among the exports, whatever the
/// file is called later. A build of another name or without a number has no known version.
fn built_version(image: &[u8]) -> Option<String> {
    let (rva, exports) = directory(image, EXPORTS)?;
    let offset = dword(exports, 12)?.checked_sub(rva)? as usize;
    let name = exports.get(offset..)?.split(|byte| *byte == 0).next()?;
    let name = std::str::from_utf8(name)
        .ok()?
        .strip_prefix("PresentMon-")?;
    let version = name.strip_suffix(".exe")?.split('-').next()?;
    let parts: Vec<&str> = version.split('.').collect();
    let is_number = |part: &&str| part.parse::<u16>().is_ok();
    ((2..=4).contains(&parts.len()) && parts.iter().all(is_number)).then(|| version.to_owned())
}

/// Only use the numeric VS_FIXEDFILEINFO in RT_VERSION / VS_VERSION_INFO.
/// Localized strings can say anything, including paths. Never infer a version from the file name.
fn file_version(image: &[u8]) -> Option<String> {
    let (rva, root) = directory(image, RESOURCES)?;
    let names = entry(root, 0, Some(16), true)?;
    let languages = entry(root, names, Some(1), true)?;
    let data = root.get(entry(root, languages, None, false)?..)?;
    let offset = dword(data, 0)?.checked_sub(rva)? as usize;
    let block = root.get(offset..)?.get(..dword(data, 4)? as usize)?;
    let info = block.get(..usize::from(word(block, 0)?))?;
    if info.len() < 40 + 52
        || word(info, 2)? != 52
        || word(info, 4)? != 0
        || !info[6..38].iter().copied().eq("VS_VERSION_INFO\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes))
        || dword(info, 40)? != 0xfeef_04bd
        || dword(info, 44)? != 0x0001_0000
    {
        return None;
    }
    let high = dword(info, 48)?;
    let low = dword(info, 52)?;
    Some(format!(
        "{}.{}.{}.{}",
        high >> 16,
        high & 0xffff,
        low >> 16,
        low & 0xffff
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_digest_covers_the_entire_file_or_is_unknown() {
        let id = Identity::from_image(b"abc", Some(3));
        assert_eq!(
            id.sha256.as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert!(id.version.is_none());
        for length in [None, Some(4)] {
            assert!(Identity::from_image(b"abc", length).sha256.is_none());
        }
    }

    /// A synthetic PE with its resource tree at file offset 0x200, RVA 0x1000.
    fn image(magic: u16) -> Vec<u8> {
        let mut bytes = vec![0; 1024];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c] = 0x80;
        let nt = &mut bytes[0x80..];
        nt[..4].copy_from_slice(b"PE\0\0");
        nt[6] = 1;
        let size: usize = if magic == 0x10b { 224 } else { 240 };
        nt[20] = size as u8;
        let optional = &mut nt[24..24 + size];
        optional[..2].copy_from_slice(&magic.to_le_bytes());
        optional[size - 132] = 16;
        optional[size - 112..size - 108].copy_from_slice(&0x1000_u32.to_le_bytes());
        optional[size - 108..size - 104].copy_from_slice(&512_u32.to_le_bytes());
        let section = &mut nt[24 + size..];
        section[12..16].copy_from_slice(&0x1000_u32.to_le_bytes());
        section[16..20].copy_from_slice(&512_u32.to_le_bytes());
        section[20..24].copy_from_slice(&512_u32.to_le_bytes());

        let root = &mut bytes[512..];
        for (at, id, target) in [
            (0_usize, 16_u32, 0x8000_0018_u32),
            (24, 1, 0x8000_0030),
            (48, 0x409, 72),
        ] {
            root[at + 14] = 1;
            root[at + 16..at + 20].copy_from_slice(&id.to_le_bytes());
            root[at + 20..at + 24].copy_from_slice(&target.to_le_bytes());
        }
        root[72..76].copy_from_slice(&0x1058_u32.to_le_bytes());
        root[76] = 92;
        let info = &mut root[88..];
        info[0] = 92;
        info[2] = 52;
        for (unit, byte) in info[6..38]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(b"VS_VERSION_INFO")
        {
            unit[0] = *byte;
        }
        info[40..44].copy_from_slice(&0xfeef_04bd_u32.to_le_bytes());
        info[44..48].copy_from_slice(&0x0001_0000_u32.to_le_bytes());
        info[48..52].copy_from_slice(&0x0002_0006_u32.to_le_bytes());
        info[52..56].copy_from_slice(&0x0001_0123_u32.to_le_bytes());
        bytes
    }

    #[test]
    fn reads_the_fixed_file_version_of_pe32_and_pe32_plus() {
        for magic in [0x10b, 0x20b] {
            let bytes = image(magic);
            let id = Identity::from_image(&bytes, Some(bytes.len() as u64));
            assert_eq!(id.version.as_deref(), Some("2.6.1.291"));
            assert!(id.sha256.is_some());
        }
    }

    /// The same file without its version, and with this name in an export directory instead.
    fn exporting(magic: u16, name: &str) -> Vec<u8> {
        let mut bytes = image(magic);
        let directories = 0x80 + 24 + if magic == 0x10b { 96 } else { 112 };
        bytes[directories + 16..directories + 24].fill(0);
        bytes[directories..directories + 4].copy_from_slice(&0x1100_u32.to_le_bytes());
        bytes[directories + 4..directories + 8].copy_from_slice(&128_u32.to_le_bytes());
        let exports = &mut bytes[768..768 + 128];
        exports.fill(0);
        exports[12..16].copy_from_slice(&0x1128_u32.to_le_bytes());
        exports[40..40 + name.len()].copy_from_slice(name.as_bytes());
        bytes
    }

    #[test]
    fn presentmon_is_known_by_the_name_it_was_linked_as() {
        for magic in [0x10b, 0x20b] {
            for (name, version) in [
                ("PresentMon-2.6.1-x64.exe", Some("2.6.1")),
                ("PresentMon-2.10.0.exe", Some("2.10.0")),
                // A local build, another program and names that are no version.
                ("PresentMon-dev-x64.exe", None),
                ("PresentMon.exe", None),
                ("Other-2.6.1-x64.exe", None),
                ("PresentMon-2-x64.exe", None),
                ("PresentMon-2.6.1.4.5-x64.exe", None),
                ("PresentMon-2..1-x64.exe", None),
                ("PresentMon-2.6.1-x64", None),
                ("", None),
            ] {
                let bytes = exporting(magic, name);
                let id = Identity::from_image(&bytes, Some(bytes.len() as u64));
                assert_eq!(id.version.as_deref(), version, "{name}");
            }
        }
        // A version resource says more.
        let id = Identity::from_image(&image(0x20b), Some(1024));
        assert_eq!(id.version.as_deref(), Some("2.6.1.291"));
    }

    #[test]
    fn a_damaged_export_directory_tells_no_version() {
        let valid = exporting(0x20b, "PresentMon-2.6.1-x64.exe");
        for end in [0, 63, 128, 151, 512, 780, 811] {
            assert_eq!(built_version(&valid[..end]), None, "{end}");
        }
        for at in [0x80 + 24 + 112, 0x80 + 24 + 116, 768 + 12] {
            let mut bytes = valid.clone();
            bytes[at..at + 4].fill(0xff);
            assert_eq!(built_version(&bytes), None, "{at}");
        }
    }

    #[test]
    fn invalid_resources_never_fall_back_to_scanning_for_a_signature() {
        let valid = image(0x20b);
        for end in [0, 63, 128, 151, 512, 600, 1023] {
            assert_eq!(file_version(&valid[..end]), None);
        }
        for at in [0x3c_usize, 512 + 16, 512 + 20, 512 + 72, 512 + 88 + 40] {
            let mut bytes = valid.clone();
            bytes[at..at + 4].fill(0xff);
            let id = Identity::from_image(&bytes, Some(bytes.len() as u64));
            assert!(id.version.is_none());
            assert!(id.sha256.is_some());
        }
    }
}
