//! What the name of a sensor says about a CPU core.
//!
//! | Named by | Such as | Counts from |
//! |---|---|---|
//! | CapFrameX and this app | `CPU Core #3 P Thread #2 (Effective)` | 1 |
//! | HWiNFO, in an attached log | `P-core 2 T1 Effective Clock` | 0 |
//! | FrameView, and this app if Windows does not tell the cores | `CPU Logical Core 5` | 0 |
//!
//! The first line is the grammar of `OverlaySensorSources` in the original. "CPU", the type and the
//! thread can be missing there. Loads that this app reads from Windows have no type, and neither
//! have the records of older versions.
//!
//! The type of a core is what its name says. It is never guessed from the threads, a clock or the
//! model of the CPU. Averages and maxima such as `CPU Cores` or `Core Max` have no number and are
//! no cores. What stands behind the number is for the caller to judge, as in `Core 0 Ratio`.

/// More cores than a PC has, and more threads than a core has. A larger number is no core.
const MAX_CORES: u32 = 1024;
const MAX_THREADS: u32 = 8;

/// The longest names have about 50 bytes.
const MAX_NAME: usize = 128;

/// The type of a core in a hybrid CPU. The order is that of the names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum CoreType {
    D,
    E,
    Lp,
    Lpe,
    P,
}

impl CoreType {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_uppercase().as_str() {
            "P" => Some(Self::P),
            "E" => Some(Self::E),
            "LPE" => Some(Self::Lpe),
            "D" => Some(Self::D),
            "LP" => Some(Self::Lp),
            _ => None,
        }
    }
}

/// A core of a CPU. One numbering goes through all cores, whatever their types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Core {
    pub number: u32,
    /// None if the name does not tell.
    pub kind: Option<CoreType>,
}

/// Whose names they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Naming {
    CapFrameX,
    Hwinfo,
    /// The numbers are those of logical processors, so they do not tell the core.
    Processors,
}

/// The parts of a name.
pub(super) struct Label<'a> {
    pub naming: Naming,
    pub core: Core,
    /// Counts from 1. None if the name has no thread.
    pub thread: Option<u32>,
    /// What stands behind the core, such as `(Effective)`.
    pub ending: &'a str,
}

impl<'a> Label<'a> {
    pub fn parse(name: &'a str) -> Option<Self> {
        if name.len() > MAX_NAME {
            return None;
        }
        let name = name.trim();
        Self::capframex(name)
            .or_else(|| Self::hwinfo(name))
            .or_else(|| Self::processor(name))
    }

    /// `CPU Core #3 P Thread #2 (Effective)`. Without a type there can be a space too many.
    fn capframex(name: &'a str) -> Option<Self> {
        let mut rest = name.strip_prefix("CPU ").unwrap_or(name);
        if next_word(&mut rest) != "Core" {
            return None;
        }
        let number = counted(&mut rest, MAX_CORES)?;
        let kind = optional(&mut rest, CoreType::parse);
        let mut thread = None;
        if optional(&mut rest, |word| (word == "Thread").then_some(())).is_some() {
            thread = Some(counted(&mut rest, MAX_THREADS).filter(|number| *number > 0)?);
        }
        Some(Self {
            naming: Naming::CapFrameX,
            core: Core { number, kind },
            thread,
            ending: rest.trim(),
        })
    }

    /// `P-core 2 T1 Effective Clock`. Only hybrid CPUs have the type in front.
    fn hwinfo(name: &'a str) -> Option<Self> {
        let (kind, rest) = if let Some(rest) = name.strip_prefix("P-core") {
            (Some(CoreType::P), rest)
        } else if let Some(rest) = name.strip_prefix("E-core") {
            (Some(CoreType::E), rest)
        } else {
            (None, name.strip_prefix("Core")?)
        };
        // "Core0 (CCD1)" has no space.
        let rest = rest.trim_start();
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (number, mut rest) = rest.split_at(digits);
        let number = decimal(number, MAX_CORES - 1)? + 1;
        let thread = optional(&mut rest, |word| {
            decimal(word.strip_prefix('T')?, MAX_THREADS - 1)
        });
        // Remarks on the core: its rank among all, "(perf #1/8)", and its die, "(CCD1)".
        let remark = rest
            .strip_suffix(')')
            .and_then(|rest| rest.rsplit_once('('));
        let ending = match remark {
            Some((ending, text)) if text.starts_with("perf #") || text.starts_with("CCD") => ending,
            _ => rest,
        };
        Some(Self {
            naming: Naming::Hwinfo,
            core: Core { number, kind },
            thread: thread.map(|number| number + 1),
            ending: ending.trim(),
        })
    }

    /// `CPU Logical Core 5`, which is the column `CPUCoreUtil%[5]` of FrameView.
    fn processor(name: &'a str) -> Option<Self> {
        let number = decimal(name.strip_prefix("CPU Logical Core ")?, MAX_CORES - 1)? + 1;
        Some(Self {
            naming: Naming::Processors,
            core: Core { number, kind: None },
            thread: None,
            ending: "",
        })
    }
}

/// Reads a number that consists of digits alone and is not larger than `max`.
pub(super) fn decimal(text: &str, max: u32) -> Option<u32> {
    let is_plain = text.bytes().all(|byte| byte.is_ascii_digit());
    let number = text.parse::<u32>().ok()?;
    (is_plain && number <= max).then_some(number)
}

/// Reads a word such as `#3`.
fn counted(text: &mut &str, max: u32) -> Option<u32> {
    decimal(next_word(text).strip_prefix('#')?, max)
}

/// Reads the next word if it is what can stand there. Any other one stays.
fn optional<'a, T>(text: &mut &'a str, read: impl FnOnce(&'a str) -> Option<T>) -> Option<T> {
    let mut rest = *text;
    let found = read(next_word(&mut rest))?;
    *text = rest;
    Some(found)
}

/// Takes the next word off a text. It is empty at the end.
fn next_word<'a>(text: &mut &'a str) -> &'a str {
    let start = text.trim_start();
    let end = start.find(char::is_whitespace).unwrap_or(start.len());
    let (word, rest) = start.split_at(end);
    *text = rest;
    word
}
