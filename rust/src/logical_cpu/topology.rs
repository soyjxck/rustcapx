//! Which core and which thread a logical processor is, and what the performance counter calls it.
//!
//! - **Groups.** Windows sorts its logical processors into groups of up to 64, and in each of them
//!   their numbers begin with 0. Here one numbering goes through all groups, in the order of the
//!   groups and of the numbers in them.
//! - **Cores.** Windows tells which processors share a core. Nothing is concluded from numbers that
//!   are next to each other. Cores count from 1, in the order of their first processor and through
//!   all CPUs of the PC, and so do the threads of each core.
//! - **Instances.** The counter calls a processor by two numbers, such as `0,17`. Its description
//!   in Windows says that the first one is the NUMA node and the second one the place in there.
//!   Others take the first one for the group. Where a PC has one node and one group, that is the
//!   same. Everywhere else the names in the counter decide: they have to be those of processors
//!   that Windows describes, and the description of the counter is tried first. If neither fits,
//!   the processors are only numbered, because a guess could show the load of another core.
//! - **Types.** No core is called P or E. Windows only ranks the cores of a hybrid CPU, and does
//!   not tell whether a lower rank is an efficient core, a dense one or one for low power.
//!   CapFrameX asks the CPU itself, which takes a thread that visits every core. That is not worth
//!   it beside a running game.

use std::collections::{BTreeMap, BTreeSet};

/// The relations that count here, `RelationProcessorCore` and `RelationNumaNode`.
pub(super) const CORE: i32 = 0;
pub(super) const NODE: i32 = 1;

// Where the fields of a `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX` are, behind its relation.
// `native` compares these numbers with the declarations of windows-sys.
pub(super) const SIZE: usize = 4;
pub(super) const NODE_NUMBER: usize = 8;
pub(super) const GROUP_COUNT: usize = 30;
pub(super) const MASKS: usize = 32;
/// Where the number of the group is in a mask, and how long a mask is.
pub(super) const GROUP: usize = size_of::<usize>();
pub(super) const MASK_LENGTH: usize = GROUP + 8;

/// A logical processor as Windows numbers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Processor {
    group: u16,
    /// Its number in the group.
    number: u8,
}

/// The two numbers by which the counter calls a logical processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Instance(pub u32, pub u32);

impl Instance {
    /// Reads a name such as `0,17`. None for the totals `0,_Total` and `_Total`, and for whatever
    /// else is not a single processor.
    pub fn from_name(name: &str) -> Option<Self> {
        let (first, second) = name.split_once(',')?;
        Some(Self(decimal(first)?, decimal(second)?))
    }
}

/// Reads a number that consists of digits alone. `parse` would also take one with a sign.
fn decimal(text: &str) -> Option<u32> {
    let is_plain = text.bytes().all(|byte| byte.is_ascii_digit());
    text.parse().ok().filter(|_| is_plain)
}

/// Which logical processors belong together.
#[derive(Debug, Default)]
pub(super) struct Topology {
    /// The processors of every core. The core with the first processor comes first.
    cores: Vec<Vec<Processor>>,
    /// The number of every NUMA node, and its processors.
    nodes: Vec<(u32, Vec<Processor>)>,
}

impl Topology {
    /// Reads what `GetLogicalProcessorInformationEx` tells about all relations. The error says what
    /// is wrong with it.
    pub fn parse(mut answer: &[u8]) -> Result<Self, &'static str> {
        let mut topology = Self::default();
        while !answer.is_empty() {
            let (record, rest) = first_record(answer).ok_or("a record has a wrong size")?;
            topology.add(record).ok_or("a record is incomplete")?;
            answer = rest;
        }
        topology.cores.retain(|threads| !threads.is_empty());
        topology.cores.sort_unstable();

        let mut processors = topology.cores.concat();
        let count = processors.len();
        processors.sort_unstable();
        processors.dedup();
        if processors.is_empty() {
            return Err("there is no core");
        }
        if processors.len() < count {
            return Err("a processor belongs to two cores");
        }
        Ok(topology)
    }

    /// Takes over a record. None if it ends too early.
    fn add(&mut self, record: &[u8]) -> Option<()> {
        match i32::from_ne_bytes(field(record, 0)?) {
            CORE => self.cores.push(processors(record)?),
            NODE => {
                let number = u32::from_ne_bytes(field(record, NODE_NUMBER)?);
                self.nodes.push((number, processors(record)?));
            }
            // Caches, packages and whatever a later Windows adds.
            _ => {}
        }
        Some(())
    }

    /// The instance and the name of every logical processor. The first one has the index 0 in the
    /// keys of the tracks. None if the counter has `listed` instances that this PC does not have.
    pub fn names(&self, listed: &BTreeSet<Instance>) -> Option<Vec<(Instance, String)>> {
        let mut names = BTreeMap::new();
        for (threads, core) in self.cores.iter().zip(1_u32..) {
            for (&processor, thread) in threads.iter().zip(1_u32..) {
                // As in CapFrameX, the only thread of a core has no number.
                let name = if threads.len() > 1 {
                    format!("CPU Core #{core} Thread #{thread}")
                } else {
                    format!("CPU Core #{core}")
                };
                names.insert(processor, name);
            }
        }

        let by_node = self.nodes.iter().flat_map(|(node, processors)| {
            let places = processors.iter().zip(0_u32..);
            places.map(move |(&processor, place)| (processor, Instance(*node, place)))
        });
        let by_group = names.keys().map(|&processor| {
            let Processor { group, number } = processor;
            (processor, Instance(group.into(), number.into()))
        });
        let schemes: [BTreeMap<Processor, Instance>; 2] = [by_node.collect(), by_group.collect()];
        let instances = schemes.into_iter().find(|instances| {
            let known: BTreeSet<Instance> = instances.values().copied().collect();
            // One that leaves out a processor would shift the numbers of those behind it.
            instances.keys().eq(names.keys()) && listed.is_subset(&known)
        })?;
        Some(instances.into_values().zip(names.into_values()).collect())
    }
}

/// Names logical processors whose cores nobody knows by their number alone. It begins with 0, as in
/// the records of FrameView, which have these names as well.
pub(super) fn numbered(listed: &BTreeSet<Instance>) -> Vec<(Instance, String)> {
    let names = (0_u32..).map(|index| format!("CPU Logical Core {index}"));
    listed.iter().copied().zip(names).collect()
}

/// Splits the answer behind its first record. None if that cannot have the size that it tells.
fn first_record(answer: &[u8]) -> Option<(&[u8], &[u8])> {
    let size = u32::from_ne_bytes(field(answer, SIZE)?) as usize;
    // One without a size would never lead to the next record.
    if size <= SIZE {
        return None;
    }
    answer.split_at_checked(size)
}

/// The processors in all masks of a record, in the order of their groups and numbers. None if the
/// record is too short for its masks.
fn processors(record: &[u8]) -> Option<Vec<Processor>> {
    // Older versions of Windows leave the number of masks of a NUMA node at 0. It has one then.
    let masks = u16::from_ne_bytes(field(record, GROUP_COUNT)?).max(1);
    let mut processors = Vec::new();
    for place in 0..usize::from(masks) {
        let at = MASKS + place * MASK_LENGTH;
        let mask = usize::from_ne_bytes(field(record, at)?);
        let group = u16::from_ne_bytes(field(record, at + GROUP)?);
        let numbers = (0..usize::BITS as u8).filter(|&number| (mask >> number) & 1 == 1);
        processors.extend(numbers.map(|number| Processor { group, number }));
    }
    processors.sort_unstable();
    Some(processors)
}

/// The bytes of a field. None if the record ends before it does.
fn field<const N: usize>(record: &[u8], at: usize) -> Option<[u8; N]> {
    record.get(at..)?.first_chunk().copied()
}
