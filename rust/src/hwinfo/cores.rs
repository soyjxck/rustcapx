//! Core labels shared by the live catalog and the reader of attached sensor logs.
//! HWiNFO numbers cores and threads from zero. Track names and design keys start at one.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Core {
    pub number: u32,
    pub kind: Option<&'static str>,
    pub thread: Option<u32>,
}

impl Core {
    /// Return the reading after the core, discarding optional rank and die annotations.
    /// Only bounded numbers and known core types may enter a track name.
    pub fn parse(label: &str) -> Option<(Self, &str)> {
        let (kind, rest) = [
            ("P-core", Some("P")),
            ("E-core", Some("E")),
            ("LP E-core", Some("LPE")),
            ("LPE-core", Some("LPE")),
            ("Core", None),
        ]
        .into_iter()
        .find_map(|(prefix, kind)| Some((kind, label.strip_prefix(prefix)?)))?;
        // Ryzen can report Core0 (CCD1) without a space.
        let rest = rest.trim_start();
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (number, rest) = rest.split_at(digits);
        if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let number = number.parse::<u32>().ok().filter(|n| *n < 1024)? + 1;
        let mut rest = rest.trim();
        let mut thread = None;
        if let Some(after) = rest.strip_prefix('T') {
            let end = after.find(char::is_whitespace).unwrap_or(after.len());
            let (index, tail) = after.split_at(end);
            if !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()) {
                thread = Some(index.parse::<u32>().ok().filter(|n| *n < 8)? + 1);
                rest = tail.trim();
            }
        }
        if let Some((ending, remark)) = rest.strip_suffix(')').and_then(|s| s.rsplit_once('('))
            && is_annotation(remark)
        {
            rest = ending.trim();
        }
        Some((
            Self {
                number,
                kind,
                thread,
            },
            rest,
        ))
    }

    pub fn name(self, quantity: &str) -> String {
        let mut name = format!("Core #{}", self.number);
        if let Some(kind) = self.kind {
            name.push(' ');
            name.push_str(kind);
        }
        if let Some(thread) = self.thread {
            name.push_str(&format!(" Thread #{thread}"));
        }
        if !quantity.is_empty() {
            name.push(' ');
            name.push_str(quantity);
        }
        name
    }
}

fn is_annotation(remark: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    remark.strip_prefix("CCD").is_some_and(digits)
        || remark
            .strip_prefix("perf #")
            .is_some_and(|rank| rank.split('/').all(digits))
}
