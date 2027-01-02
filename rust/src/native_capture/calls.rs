//! Finds out what became of every `Present` call. Nothing here calls Windows.
//!
//! Each runtime writes one event when a call begins and one when it returns. Both come from the
//! calling thread, and only the first names the swap chain. A return belongs to the most recent
//! open call on that thread in the same runtime. Calls can nest when a thread waiting in
//! `Present` answers a window message by presenting with another swap chain.
//!
//! # What is not known stays unknown
//!
//! - A call whose return is missing counts as a frame without a result. Its start proves that it
//!   was made, and nothing says that the runtime refused it.
//! - No return is matched across a gap in the events. It could be that of a call nobody saw.
//! - A return without a call is counted and changes nothing else.
//!
//! # What is kept
//!
//! The latest events wait, because earlier ones can still be on their way: ETW buffers events per
//! processor, and those of a thread that moves to another one can be delivered before the ones it
//! wrote earlier. So the result does not depend on the order of delivery. Once an event is old
//! enough, only the calls that are frames are kept, and all others are counted. A process that
//! tries one frame a thousand times fills neither the memory nor the recording.
//!
//! A preview cannot wait for that long. It has a [ledger of its own](Ledger::of_a_preview), which
//! matches the same events much sooner and only keeps the latest frames.
//!
//! Sources:
//! - PresentMon matches by thread, leaves failed calls out and knows three of the four results of
//!   an invisible frame: `RuntimePresentStart` and `RuntimePresentStop` in
//!   <https://github.com/GameTechDev/PresentMon/blob/main/PresentData/PresentMonTraceConsumer.cpp>,
//!   "Ignore failed and lost presents" in
//!   <https://github.com/GameTechDev/PresentMon/blob/main/PresentMon/OutputThread.cpp>
//! - Flags of a call: <https://learn.microsoft.com/windows/win32/direct3ddxgi/dxgi-present>
//! - Its results: `winerror.h` of the Windows SDK, which is quoted here, and
//!   <https://learn.microsoft.com/windows/win32/direct3ddxgi/dxgi-status>
//! - Direct3D 9 flags and results: Windows SDK, `shared/d3d9.h` (D3DPRESENT_*,
//!   MAKE_D3DHRESULT and MAKE_D3DSTATUS, facility 0x876).
//! - Why events can arrive out of order:
//!   <https://learn.microsoft.com/windows/win32/etw/logging-mode-constants>
//!   (`EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING`)

use std::collections::BTreeMap;
use std::mem;

/// `DXGI_PRESENT_TEST`: the call checks the swap chain and presents nothing.
pub(super) const TEST: u32 = 0x1;
/// `DXGI_PRESENT_DO_NOT_WAIT`: DXGI refuses the call instead of blocking it.
pub(super) const DO_NOT_WAIT: u32 = 0x8;
/// `DXGI_PRESENT_ALLOW_TEARING`: what the process asked for, not what the display did.
pub(super) const ALLOW_TEARING: u32 = 0x200;

/// `DXGI_ERROR_WAS_STILL_DRAWING`: the GPU was busy, and the call "was neither executed nor
/// scheduled". Programs usually try the same frame again.
pub(super) const STILL_DRAWING: u32 = 0x887A_000A;
/// `DXGI_STATUS_OCCLUDED`: "The Present operation was invisible to the user."
pub(super) const OCCLUDED: u32 = 0x087A_0001;
/// All results that say so of a call that succeeded. The others are
/// `DXGI_STATUS_NO_DESKTOP_ACCESS`, `DXGI_STATUS_GRAPHICS_VIDPN_SOURCE_IN_USE` and
/// `DXGI_STATUS_MODE_CHANGE_IN_PROGRESS`. After `DXGI_STATUS_MODE_CHANGED`, DXGI has presented the
/// frame again by itself, so that one is not among them.
const NOT_VISIBLE: [u32; 4] = [OCCLUDED, 0x087A_0005, 0x087A_0006, 0x087A_0008];

/// In D3D9 the bit that DXGI uses for a test is D3DPRESENT_DONOTWAIT.
const D3DPRESENT_DONOTWAIT: u32 = 0x1;
/// DONOTFLIP, UPDATEOVERLAYONLY and HIDEOVERLAY are not evidence of a new frame.
const D3D9_NO_FRAME: u32 = 0x4 | 0x20 | 0x40;
const D3DERR_WASSTILLDRAWING: u32 = 0x8876_021C;
const S_PRESENT_OCCLUDED: u32 = 0x0876_0878;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Runtime {
    Dxgi,
    D3d9,
}

impl Runtime {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Dxgi => "DXGI",
            Self::D3d9 => "D3D9",
        }
    }
}

/// A translation layer can present through both runtimes on the same thread. Neither
/// the thread ID nor a swap-chain address identifies the runtime.
pub(super) type Chain = (Runtime, u64);

/// So many events wait for earlier ones. ETW hands over what it holds once per second, and no
/// process makes 250 000 calls in that time. The oldest are matched once there are twice as many,
/// which take 40 MB.
const LATE_EVENTS: usize = 500_000;
/// The same for a preview, which ETW may now and then deliver an event too late for. That costs a
/// frame on the screen and none in the recording.
const LATE_PREVIEW_EVENTS: usize = 5_000;
/// The latest frames a preview holds, those of all swap chains together. It shows up to 1500 of the
/// one that presents most, so others may present as often beside it.
const PREVIEW_CALLS: usize = 6_000;
/// The most calls that are open at once. A thread has one, or a few that lie inside each other.
const MAX_OPEN: usize = 64;
/// The most swap chains that are told apart, as in a capture with PresentMon.
const MAX_SWAP_CHAINS: usize = 4096;

/// The start of one `Present` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Present {
    pub runtime: Runtime,
    pub qpc: i64,
    /// Where the swap chain lies in its process. Only ever compared, never followed.
    pub swap_chain: u64,
    /// The thread that made the call.
    pub thread: u32,
    pub flags: u32,
    pub sync_interval: Option<u32>,
    /// How many notices about lost events came before this event. Between two events with
    /// different counts, others may have gone unseen.
    pub losses: u32,
}

impl Present {
    pub(super) fn chain(&self) -> Chain {
        (self.runtime, self.swap_chain)
    }

    fn skips_frame(&self) -> bool {
        let mask = match self.runtime {
            Runtime::Dxgi => TEST,
            Runtime::D3d9 => D3D9_NO_FRAME,
        };
        self.flags & mask != 0
    }
}

/// The return of one `Present` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Return {
    pub runtime: Runtime,
    pub qpc: i64,
    pub thread: u32,
    /// The `HRESULT` that the process got.
    pub result: u32,
    /// As in [`Present::losses`].
    pub losses: u32,
}

/// One `Present` call from its start to its return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Call {
    pub present: Present,
    /// `None` if the return was not seen.
    pub returned: Option<Return>,
}

impl Call {
    fn without_return(present: Present) -> Self {
        Self {
            present,
            returned: None,
        }
    }
}

/// Counts of the calls on one swap chain.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Tally {
    /// Calls that only tested the swap chain. They count nowhere else.
    pub tests: u64,
    /// Direct3D 9 calls that suppress a flip or only control an overlay.
    pub no_flip: u64,
    /// Calls that the runtime refused because the GPU was still busy.
    pub still_drawing: u64,
    /// Calls that the runtime refused with any other error.
    pub failed: u64,
    /// When the first of these calls began, and its error.
    pub first_error: Option<(i64, u32)>,
    /// Frames that the runtime took and called invisible.
    pub not_visible: u64,
    /// Frames whose return should have been seen and was not.
    pub unanswered: u64,
    /// Calls that did not want to wait, refused ones included.
    pub do_not_wait: u64,
    /// Calls that allowed tearing, refused ones included.
    pub allow_tearing: u64,
}

impl Tally {
    /// Counts a call and returns whether it is a frame. One that is still going on has no return to
    /// miss.
    fn count(&mut self, call: &Call, in_flight: bool) -> bool {
        let runtime = call.present.runtime;
        if call.present.skips_frame() {
            match runtime {
                Runtime::Dxgi => self.tests += 1,
                Runtime::D3d9 => self.no_flip += 1,
            }
            return false;
        }
        let (do_not_wait, busy) = match runtime {
            Runtime::Dxgi => {
                self.allow_tearing += u64::from(call.present.flags & ALLOW_TEARING != 0);
                (DO_NOT_WAIT, STILL_DRAWING)
            }
            Runtime::D3d9 => (D3DPRESENT_DONOTWAIT, D3DERR_WASSTILLDRAWING),
        };
        self.do_not_wait += u64::from(call.present.flags & do_not_wait != 0);
        match call.returned.map(|returned| returned.result) {
            Some(result) if result == busy => {
                self.still_drawing += 1;
                false
            }
            // The highest bit of an HRESULT says that the call failed.
            Some(error) if error >> 31 == 1 => {
                self.failed += 1;
                let error = (call.present.qpc, error);
                self.first_error = self.first_error.into_iter().chain([error]).min();
                false
            }
            Some(status) => {
                self.not_visible += u64::from(match runtime {
                    Runtime::Dxgi => NOT_VISIBLE.contains(&status),
                    Runtime::D3d9 => status == S_PRESENT_OCCLUDED,
                });
                true
            }
            None => {
                self.unanswered += u64::from(!in_flight);
                true
            }
        }
    }
}

/// What became of the calls of a recording.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Account {
    /// The calls that are frames, not always in the order of time.
    pub frames: Vec<Call>,
    /// All calls, counted by runtime and swap-chain address.
    pub chains: BTreeMap<Chain, Tally>,
    /// Returns that belong to a call.
    pub returns: u64,
    /// Returns whose call was never seen to begin, although others of the same thread were.
    pub strays: u64,
    /// Calls on swap chains beyond [`MAX_SWAP_CHAINS`].
    pub left_out: u64,
    /// Calls that a monitoring no longer holds.
    pub forgotten: u64,
    /// This was a monitoring, which only has its latest calls.
    pub monitored: bool,
}

impl Account {
    /// The counts of all swap chains together, also of those without a frame.
    pub(super) fn total(&self) -> Tally {
        let mut total = Tally::default();
        for tally in self.chains.values() {
            total.tests += tally.tests;
            total.no_flip += tally.no_flip;
            total.still_drawing += tally.still_drawing;
            total.failed += tally.failed;
            let errors = [total.first_error, tally.first_error];
            total.first_error = errors.into_iter().flatten().min();
            total.not_visible += tally.not_visible;
            total.unanswered += tally.unanswered;
            total.do_not_wait += tally.do_not_wait;
            total.allow_tearing += tally.allow_tearing;
        }
        total
    }
}

/// One event of a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Record {
    Start(Present),
    Return(Return),
}

impl Record {
    fn qpc(&self) -> i64 {
        match self {
            Self::Start(present) => present.qpc,
            Self::Return(returned) => returned.qpc,
        }
    }

    fn can_become_a_frame(&self) -> bool {
        matches!(self, Self::Start(present) if !present.skips_frame())
    }
}

/// Files the events of a recording and matches them once no earlier ones can follow.
#[derive(Debug, Clone)]
pub(super) struct Ledger {
    /// The most frames to keep. With them a recording is full.
    limit: usize,
    /// A preview never gets full and keeps about so many of the latest frames instead.
    latest: usize,
    /// How many of the latest events wait for earlier ones.
    late: usize,
    /// A monitoring forgets the calls that a recording keeps.
    forgetful: bool,
    /// Calls that begin between these times belong to the recording. Both ends do, too.
    since: i64,
    until: i64,
    /// The events that wait. In the order of delivery, which is not always the order of time.
    recent: Vec<Record>,
    /// How many of them can become a frame.
    starts: usize,
    /// The time of the latest event.
    newest: i64,
    /// A call did not fit any more. Without it, no later return can be matched, so this takes
    /// nothing else.
    overflowed: bool,
    /// Calls that have not returned yet, in the order of time.
    open: Vec<Pending>,
    /// The threads that have made a call. No more than [`MAX_OPEN`] are remembered.
    threads: Vec<(Runtime, u32)>,
    account: Account,
}

#[derive(Debug, Clone)]
struct Pending {
    present: Present,
    /// A subsequent start on the same thread and swap chain is evidence of
    /// a missing return only if the enclosing call never receives a result.
    reentered: bool,
}

impl Ledger {
    /// Everything belongs to the recording until [`Self::begin`] tells what does.
    pub(super) fn new(limit: usize) -> Self {
        Self {
            limit,
            latest: usize::MAX,
            late: LATE_EVENTS,
            forgetful: false,
            since: i64::MIN,
            until: i64::MAX,
            recent: Vec::new(),
            starts: 0,
            newest: i64::MIN,
            overflowed: false,
            open: Vec::new(),
            threads: Vec::new(),
            account: Account::default(),
        }
    }

    /// One that takes nothing any more.
    pub(super) fn closed() -> Self {
        Self {
            overflowed: true,
            ..Self::new(0)
        }
    }

    /// One that always has the latest frames at hand, also if a process tries each of them a
    /// thousand times. Its counts are those of all calls.
    pub(super) fn of_a_preview() -> Self {
        Self {
            latest: PREVIEW_CALLS,
            late: LATE_PREVIEW_EVENTS,
            ..Self::new(usize::MAX)
        }
    }

    /// Holds only the latest events, at least so many and less than twice as many. It never gets
    /// full.
    pub(super) fn keep_recent(&mut self, events: usize) {
        self.late = events.max(1);
        self.forgetful = true;
    }

    /// Calls that begin between these times belong to the recording. Both ends do, too.
    ///
    /// Events are delivered on another thread, so some that belong to it may be here already. They
    /// stay, unlike the older ones.
    pub(super) fn begin(&mut self, since: i64, until: i64) {
        let filed = mem::take(&mut self.recent);
        *self = Self {
            latest: self.latest,
            late: self.late,
            forgetful: self.forgetful,
            since,
            until,
            ..Self::new(self.limit)
        };
        for record in filed {
            if record.qpc() >= since {
                self.push(record);
            }
        }
    }

    /// The recording ends here already. It never gets longer.
    pub(super) fn cut(&mut self, until: i64) {
        self.until = self.until.min(until);
    }

    fn covers(&self, qpc: i64) -> bool {
        (self.since..=self.until).contains(&qpc)
    }

    /// Files the start of a call. Returns whether it can become a frame of the recording.
    pub(super) fn start(&mut self, present: Present) -> bool {
        self.overflowed |= self.is_full();
        if self.overflowed || present.qpc < self.since {
            return false;
        }
        // A call from after the end is filed as well: it has to be there to take its own return.
        let record = Record::Start(present);
        self.push(record);
        record.can_become_a_frame() && self.covers(present.qpc)
    }

    /// Files the return of a call.
    pub(super) fn stop(&mut self, returned: Return) {
        if !self.overflowed && returned.qpc >= self.since {
            self.push(Record::Return(returned));
        }
    }

    /// How far the recording reaches if it takes no more calls.
    pub(super) fn full_at(&self) -> Option<i64> {
        (self.overflowed || self.is_full()).then_some(self.newest)
    }

    fn is_full(&self) -> bool {
        let kept = self.account.frames.len() + self.open.len() + self.starts;
        !self.forgetful && kept >= self.limit
    }

    /// The time of the latest event, if there is one.
    pub(super) fn newest(&self) -> Option<i64> {
        (!self.recent.is_empty()).then_some(self.newest)
    }

    /// Matches what is left and closes the books.
    pub(super) fn close(mut self) -> Account {
        self.account.monitored = mem::take(&mut self.forgetful);
        self.settle(0);
        for open in mem::take(&mut self.open) {
            self.conclude(Call::without_return(open.present), !open.reentered);
        }
        // The recording may have been cut after some of them were filed.
        let covered = self.since..=self.until;
        self.account
            .frames
            .retain(|call| covered.contains(&call.present.qpc));
        self.account
    }

    fn push(&mut self, record: Record) {
        self.newest = self.newest.max(record.qpc());
        self.starts += usize::from(record.can_become_a_frame());
        self.recent.push(record);
        if self.recent.len() >= self.late.saturating_mul(2) {
            self.settle(self.late);
        }
    }

    /// Matches all events but the latest, for which earlier ones may still be on their way.
    fn settle(&mut self, late: usize) {
        let mut recent = mem::take(&mut self.recent);
        // The sort is stable: events with the same time stamp stay in the order of delivery.
        recent.sort_by_key(Record::qpc);
        let due = recent.len().saturating_sub(late);
        for record in recent.drain(..due) {
            match record {
                Record::Start(present) => self.enter(present),
                Record::Return(returned) => self.leave(returned),
            }
        }
        self.starts = recent
            .iter()
            .filter(|record| record.can_become_a_frame())
            .count();
        self.recent = recent;
    }

    /// A thread begins a call.
    fn enter(&mut self, present: Present) {
        // A repeated start may be a retry inside the outer call. Keep the
        // bounded stack until the results arrive. Otherwise a refused outer
        // call looks like a frame and its return looks like a lost start.
        let mut repeated = false;
        for open in &mut self.open {
            if open.present.runtime == present.runtime && open.present.thread == present.thread {
                repeated |= open.present.swap_chain == present.swap_chain;
                open.reentered |= repeated;
            }
        }
        if self.open.len() == MAX_OPEN {
            let oldest = self.open.remove(0);
            self.conclude(Call::without_return(oldest.present), false);
        }
        self.open.push(Pending {
            present,
            reentered: false,
        });
        let thread = (present.runtime, present.thread);
        if self.threads.len() < MAX_OPEN && !self.threads.contains(&thread) {
            self.threads.push(thread);
        }
    }

    /// A thread returns from the call that it began last.
    fn leave(&mut self, returned: Return) {
        let thread = (returned.runtime, returned.thread);
        let last = self
            .open
            .iter()
            .rposition(|open| (open.present.runtime, open.present.thread) == thread);
        let own = last.filter(|index| {
            let open = &self.open[*index].present;
            open.losses == returned.losses && open.qpc <= returned.qpc
        });
        if let Some(index) = own {
            let present = self.open.remove(index).present;
            self.account.returns += 1;
            let call = Call {
                present,
                returned: Some(returned),
            };
            self.conclude(call, false);
        } else if self.covers(returned.qpc) && self.threads.contains(&thread) {
            // The first return of a thread can be that of a call from before the recording.
            self.account.strays += 1;
        }
    }

    /// Decides whether a call is a frame of the recording.
    fn conclude(&mut self, call: Call, in_flight: bool) {
        if !self.covers(call.present.qpc) {
            return;
        }
        if self.forgetful {
            self.account.forgotten += 1;
            return;
        }
        let swap_chain = call.present.chain();
        let chains = &mut self.account.chains;
        if chains.len() >= MAX_SWAP_CHAINS && !chains.contains_key(&swap_chain) {
            self.account.left_out += 1;
            return;
        }
        let tally = chains.entry(swap_chain).or_default();
        if tally.count(&call, in_flight) {
            let frames = &mut self.account.frames;
            frames.push(call);
            // Not with every frame, because those that stay move up.
            if frames.len() >= self.latest.saturating_add(self.latest / 4) {
                frames.drain(..frames.len() - self.latest);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: u32 = 0;
    const DEVICE_REMOVED: u32 = 0x887A_0005;
    const INVALID_CALL: u32 = 0x887A_0001;
    /// Two swap chains.
    const A: u64 = 0xA;
    const B: u64 = 0xB;
    /// The recording covers the ticks 0 to this one.
    const END: i64 = 1000;

    fn present(thread: u32, swap_chain: u64, qpc: i64) -> Present {
        Present {
            runtime: Runtime::Dxgi,
            qpc,
            swap_chain,
            thread,
            flags: 0,
            sync_interval: Some(0),
            losses: 0,
        }
    }

    fn start(thread: u32, swap_chain: u64, qpc: i64) -> Record {
        Record::Start(present(thread, swap_chain, qpc))
    }

    fn stop(thread: u32, result: u32, qpc: i64) -> Record {
        Record::Return(Return {
            runtime: Runtime::Dxgi,
            qpc,
            thread,
            result,
            losses: 0,
        })
    }

    /// The same event after so many notices about lost ones.
    fn after(losses: u32, record: Record) -> Record {
        match record {
            Record::Start(present) => Record::Start(Present { losses, ..present }),
            Record::Return(returned) => Record::Return(Return { losses, ..returned }),
        }
    }

    fn ledger() -> Ledger {
        let mut ledger = Ledger::new(100);
        ledger.begin(0, END);
        ledger
    }

    fn file(ledger: &mut Ledger, records: &[Record]) {
        for record in records {
            match *record {
                Record::Start(present) => {
                    ledger.start(present);
                }
                Record::Return(returned) => ledger.stop(returned),
            }
        }
    }

    fn account(records: &[Record]) -> Account {
        let mut ledger = ledger();
        file(&mut ledger, records);
        ledger.close()
    }

    /// Swap chain, start and return of all frames in the order of time.
    fn frames(account: &Account) -> Vec<(u64, i64, Option<i64>)> {
        let mut frames: Vec<_> = account
            .frames
            .iter()
            .map(|call| {
                let returned = call.returned.map(|returned| returned.qpc);
                (call.present.swap_chain, call.present.qpc, returned)
            })
            .collect();
        frames.sort_by_key(|(_, start, _)| *start);
        frames
    }

    #[test]
    fn a_return_belongs_to_the_last_call_of_its_thread() {
        // Two threads present with a swap chain each, and their calls overlap.
        let account = account(&[
            start(1, A, 10),
            start(2, B, 12),
            stop(1, OK, 14),
            stop(2, OCCLUDED, 19),
            start(1, A, 20),
            stop(1, OK, 21),
        ]);
        assert_eq!(
            frames(&account),
            [(A, 10, Some(14)), (B, 12, Some(19)), (A, 20, Some(21))]
        );
        assert_eq!(account.chains[&(Runtime::Dxgi, A)], Tally::default());
        assert_eq!(account.chains[&(Runtime::Dxgi, B)].not_visible, 1);
        assert_eq!((account.returns, account.strays), (3, 0));
    }

    #[test]
    fn one_swap_chain_can_be_presented_by_several_threads() {
        // As a frame generation does with a thread that paces its frames.
        let account = account(&[
            start(1, A, 10),
            stop(1, OK, 11),
            start(2, A, 20),
            stop(2, STILL_DRAWING, 21),
            start(2, A, 22),
            stop(2, OK, 23),
        ]);
        assert_eq!(frames(&account), [(A, 10, Some(11)), (A, 22, Some(23))]);
        assert_eq!(account.chains[&(Runtime::Dxgi, A)].still_drawing, 1);
    }

    #[test]
    fn calls_can_lie_inside_each_other() {
        let account = account(&[
            start(1, A, 10),
            start(1, B, 11),
            stop(1, STILL_DRAWING, 12),
            start(1, B, 13),
            stop(1, OK, 14),
            stop(1, OCCLUDED, 30),
            start(1, A, 40),
            stop(1, OK, 41),
        ]);
        assert_eq!(
            frames(&account),
            [(A, 10, Some(30)), (B, 13, Some(14)), (A, 40, Some(41))]
        );
        assert_eq!(account.chains[&(Runtime::Dxgi, A)].not_visible, 1);
        assert_eq!(account.chains[&(Runtime::Dxgi, B)].still_drawing, 1);
        assert_eq!(account.strays, 0);
    }

    #[test]
    fn the_order_of_delivery_changes_nothing() {
        let written: Vec<Record> = (0..60)
            .flat_map(|n| {
                let (thread, swap_chain) = if n % 2 == 0 { (1, A) } else { (2, B) };
                let result = if n % 3 == 0 { STILL_DRAWING } else { OK };
                [
                    start(thread, swap_chain, 10 * n),
                    // Longer than it takes the other thread to begin its next call.
                    stop(thread, result, 10 * n + 13),
                ]
            })
            .collect();
        let expected = account(&written);
        assert_eq!((expected.returns, expected.strays), (60, 0));
        assert_eq!(expected.frames.len(), 40);

        let mut reversed = written.clone();
        reversed.reverse();
        // The buffers of three processors, one after the other.
        let by_processor: Vec<Record> = (0..3)
            .flat_map(|processor| written.iter().copied().skip(processor).step_by(3))
            .collect();
        for delivered in [reversed, by_processor] {
            assert_eq!(account(&delivered), expected);
        }
    }

    /// Numbers that look random and are the same in every run (xorshift).
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % sides
        }
    }

    /// The process keeps its own books, which know nothing of events.
    #[test]
    fn a_long_recording_matches_what_the_process_did() {
        const RESULTS: [u32; 5] = [OK, OK, OCCLUDED, STILL_DRAWING, DEVICE_REMOVED];
        /// By so many places an event can be late.
        const JITTER: u64 = 64;
        let mut dice = Dice(0x5EED);
        let mut written: Vec<Record> = Vec::new();
        let mut expected: Vec<(u64, i64, Option<i64>)> = Vec::new();
        let (mut returns, mut tests, mut refused) = (0, 0, 0);
        // The calls that three threads are in, with a swap chain of their own for every depth.
        let mut inside: [Vec<Present>; 3] = Default::default();
        for now in 1..=20_000 {
            let thread = dice.roll(3);
            let calls = &mut inside[thread as usize];
            let depth = calls.len() as u64;
            if let Some(call) = calls.pop_if(|_| depth == 3 || dice.roll(2) == 0) {
                let result = RESULTS[dice.roll(5) as usize];
                written.push(stop(thread as u32, result, now));
                returns += 1;
                if call.skips_frame() {
                    continue;
                }
                if matches!(result, STILL_DRAWING | DEVICE_REMOVED) {
                    refused += 1;
                } else {
                    expected.push((call.swap_chain, call.qpc, Some(now)));
                }
            } else {
                let mut call = present(thread as u32, 10 * thread + depth, now);
                if dice.roll(6) == 0 {
                    call.flags = TEST;
                    tests += 1;
                }
                written.push(Record::Start(call));
                calls.push(call);
            }
        }
        for call in inside.iter().flatten().filter(|call| !call.skips_frame()) {
            expected.push((call.swap_chain, call.qpc, None));
        }
        expected.sort_by_key(|(_, start, _)| *start);

        let mut delivered: Vec<(u64, Record)> = (0..)
            .zip(written)
            .map(|(place, record)| (place + dice.roll(JITTER), record))
            .collect();
        delivered.sort_by_key(|(place, _)| *place);
        let mut ledger = Ledger {
            limit: usize::MAX,
            late: JITTER as usize,
            ..ledger()
        };
        ledger.begin(0, i64::MAX);
        for (_, record) in delivered {
            file(&mut ledger, &[record]);
            assert!(ledger.recent.len() < 2 * JITTER as usize);
        }
        let account = ledger.close();
        assert_eq!(frames(&account), expected);
        assert_eq!((account.returns, account.strays), (returns, 0));
        let total = account.total();
        assert_eq!(total.tests, tests);
        assert_eq!(total.still_drawing + total.failed, refused);
        assert_eq!(total.unanswered, 0);
    }

    #[test]
    fn what_dxgi_refused_is_no_frame() {
        let account = account(&[
            start(1, A, 10),
            stop(1, OK, 11),
            // The process tries the next frame three times.
            start(1, A, 20),
            stop(1, STILL_DRAWING, 21),
            start(1, A, 22),
            stop(1, STILL_DRAWING, 23),
            start(1, A, 24),
            stop(1, OK, 25),
            // Then the graphics driver is updated.
            start(1, A, 30),
            stop(1, DEVICE_REMOVED, 31),
            start(1, A, 40),
            stop(1, INVALID_CALL, 41),
        ]);
        assert_eq!(frames(&account), [(A, 10, Some(11)), (A, 24, Some(25))]);
        let expected = Tally {
            still_drawing: 2,
            failed: 2,
            first_error: Some((30, DEVICE_REMOVED)),
            ..Tally::default()
        };
        assert_eq!(account.chains[&(Runtime::Dxgi, A)], expected);
        assert_eq!(account.total(), expected);
    }

    #[test]
    fn every_success_is_a_frame_and_some_are_called_invisible() {
        // S_OK, DXGI_STATUS_CLIPPED, DXGI_STATUS_MODE_CHANGED, DXGI_STATUS_PRESENT_REQUIRED and
        // the last code that is no error.
        for result in [0, 0x087A_0002, 0x087A_0007, 0x087A_002F, 0x7FFF_FFFF] {
            let account = account(&[start(1, A, 10), stop(1, result, 11)]);
            assert_eq!(account.frames.len(), 1, "{result:#x}");
            assert_eq!(
                account.chains[&(Runtime::Dxgi, A)],
                Tally::default(),
                "{result:#x}"
            );
        }
        for result in NOT_VISIBLE {
            let account = account(&[start(1, A, 10), stop(1, result, 11)]);
            assert_eq!(account.frames.len(), 1, "{result:#x}");
            assert_eq!(
                account.chains[&(Runtime::Dxgi, A)].not_visible,
                1,
                "{result:#x}"
            );
        }
        // The first code that is one, and one from another part of Windows.
        for result in [0x8000_0000, 0x8876_0870] {
            let account = account(&[start(1, A, 10), stop(1, result, 11)]);
            assert!(account.frames.is_empty(), "{result:#x}");
            assert_eq!(
                account.chains[&(Runtime::Dxgi, A)].first_error,
                Some((10, result))
            );
        }
    }

    #[test]
    fn the_first_error_of_several_swap_chains_is_the_earliest() {
        let account = account(&[
            start(1, B, 10),
            stop(1, INVALID_CALL, 11),
            start(1, A, 20),
            stop(1, DEVICE_REMOVED, 21),
            start(1, A, 30),
            stop(1, INVALID_CALL, 31),
        ]);
        assert_eq!(
            account.chains[&(Runtime::Dxgi, A)].first_error,
            Some((20, DEVICE_REMOVED))
        );
        let total = account.total();
        assert_eq!(total.first_error, Some((10, INVALID_CALL)));
        assert_eq!(total.failed, 3);
    }

    #[test]
    fn a_test_is_no_frame_and_has_a_return_of_its_own() {
        let test = |qpc| {
            Record::Start(Present {
                flags: TEST | ALLOW_TEARING,
                ..present(1, A, qpc)
            })
        };
        let account = account(&[
            test(10),
            stop(1, OCCLUDED, 11),
            test(20),
            stop(1, DEVICE_REMOVED, 21),
            start(1, A, 30),
            stop(1, OK, 31),
            // The return of this one is missing, and it is still no frame.
            test(40),
            test(50),
        ]);
        assert_eq!(frames(&account), [(A, 30, Some(31))]);
        let expected = Tally {
            tests: 4,
            ..Tally::default()
        };
        assert_eq!(account.chains[&(Runtime::Dxgi, A)], expected);
    }

    #[test]
    fn flags_are_counted_for_refused_calls_as_well() {
        let call = |flags, qpc| {
            Record::Start(Present {
                flags,
                ..present(1, A, qpc)
            })
        };
        let account = account(&[
            call(DO_NOT_WAIT, 10),
            stop(1, STILL_DRAWING, 11),
            call(DO_NOT_WAIT | ALLOW_TEARING, 20),
            stop(1, OK, 21),
        ]);
        let expected = Tally {
            still_drawing: 1,
            do_not_wait: 2,
            allow_tearing: 1,
            ..Tally::default()
        };
        assert_eq!(account.chains[&(Runtime::Dxgi, A)], expected);
    }

    #[test]
    fn repeated_swap_chain_starts_can_still_have_two_distinct_results() {
        for (outer, expected) in [
            (OK, vec![(A, 10, Some(15)), (A, 12, Some(13))]),
            (DEVICE_REMOVED, vec![(A, 12, Some(13))]),
        ] {
            let calls = account(&[
                start(1, A, 10),
                start(1, A, 12),
                stop(1, OK, 13),
                stop(1, outer, 15),
            ]);
            assert_eq!(frames(&calls), expected);
            assert_eq!(
                (calls.returns, calls.strays, calls.total().unanswered),
                (2, 0, 0)
            );
            assert_eq!(calls.total().failed, u64::from(outer == DEVICE_REMOVED));
        }
    }

    #[test]
    fn a_call_without_a_return_is_a_frame_without_a_result() {
        let account = account(&[
            start(1, A, 10),
            start(1, A, 20),
            stop(1, OK, 25),
            start(1, A, 30),
        ]);
        assert_eq!(
            frames(&account),
            [(A, 10, None), (A, 20, Some(25)), (A, 30, None)]
        );
        // The last one was still going on.
        assert_eq!(account.chains[&(Runtime::Dxgi, A)].unanswered, 1);
    }

    #[test]
    fn a_missed_return_takes_the_calls_inside_it_along() {
        let account = account(&[
            start(1, A, 10),
            start(1, B, 11),
            // Another thread is not concerned.
            start(2, B, 12),
            start(1, A, 20),
            stop(1, OK, 21),
            stop(2, OK, 22),
        ]);
        assert_eq!(
            frames(&account),
            [
                (A, 10, None),
                (B, 11, None),
                (B, 12, Some(22)),
                (A, 20, Some(21)),
            ]
        );
        assert_eq!(account.total().unanswered, 2);
        assert_eq!(account.strays, 0);
    }

    #[test]
    fn without_any_return_every_call_is_a_frame() {
        let calls: Vec<Record> = (0..50).map(|n| start(1, A, 10 * n)).collect();
        let account = account(&calls);
        assert_eq!(account.frames.len(), 50);
        assert_eq!(account.returns, 0);
        assert_eq!(account.chains[&(Runtime::Dxgi, A)].unanswered, 49);
    }

    #[test]
    fn no_return_is_matched_across_a_gap() {
        let account = account(&[
            start(1, A, 10),
            // The return of that call, or of one that was lost.
            after(1, stop(1, DEVICE_REMOVED, 30)),
            after(1, start(1, A, 40)),
            after(1, stop(1, OK, 41)),
        ]);
        assert_eq!(frames(&account), [(A, 10, None), (A, 40, Some(41))]);
        assert_eq!(account.chains[&(Runtime::Dxgi, A)].unanswered, 1);
        assert_eq!(account.chains[&(Runtime::Dxgi, A)].failed, 0);
        assert_eq!(account.strays, 1);
    }

    #[test]
    fn a_return_without_a_call_is_only_counted() {
        let account = account(&[
            // Its call was going on when the recording began.
            stop(1, OK, 5),
            start(1, A, 10),
            stop(1, OK, 11),
            // Here a start is missing.
            stop(1, DEVICE_REMOVED, 15),
            start(1, A, 20),
            stop(1, OK, 21),
        ]);
        assert_eq!(frames(&account), [(A, 10, Some(11)), (A, 20, Some(21))]);
        assert_eq!(account.chains[&(Runtime::Dxgi, A)], Tally::default());
        assert_eq!((account.returns, account.strays), (2, 1));
    }

    #[test]
    fn a_thread_that_dies_inside_a_call_does_not_spoil_the_next() {
        // Windows gives its ID to a new thread, which presents with another swap chain.
        let account = account(&[
            start(1, A, 10),
            start(1, B, 50),
            stop(1, OK, 52),
            start(1, B, 60),
            stop(1, OK, 62),
        ]);
        assert_eq!(
            frames(&account),
            [(A, 10, None), (B, 50, Some(52)), (B, 60, Some(62))]
        );
        assert_eq!(account.chains[&(Runtime::Dxgi, B)], Tally::default());
    }

    #[test]
    fn calls_count_from_the_start_of_the_recording_to_its_end() {
        let mut ledger = Ledger::new(100);
        // All of this arrives before the ledger is told when the recording begins.
        file(
            &mut ledger,
            &[
                start(1, A, -9),
                stop(1, DEVICE_REMOVED, -8),
                start(1, A, -5),
                start(2, B, 0),
            ],
        );
        ledger.begin(0, END);
        assert_eq!((ledger.recent.len(), ledger.starts), (1, 1));
        // And this after it. The first return is that of a call from before.
        assert!(!ledger.start(present(1, A, -1)));
        file(&mut ledger, &[stop(1, OK, 2), stop(2, OK, 3)]);
        assert!(ledger.start(present(1, A, END)));
        // The last call may return later, and the ones after it have returns of their own.
        file(&mut ledger, &[stop(1, OK, END + 40)]);
        assert!(!ledger.start(present(1, A, END + 50)));
        file(&mut ledger, &[stop(1, DEVICE_REMOVED, END + 60)]);
        let account = ledger.close();
        assert_eq!(
            frames(&account),
            [(B, 0, Some(3)), (A, END, Some(END + 40))]
        );
        assert_eq!(account.chains[&(Runtime::Dxgi, A)], Tally::default());
        assert_eq!(account.strays, 0);
    }

    #[test]
    fn a_closed_ledger_takes_nothing() {
        let mut ledger = Ledger::closed();
        assert!(!ledger.start(present(1, A, 10)));
        file(&mut ledger, &[stop(1, OK, 11)]);
        assert_eq!(ledger.newest(), None);
        assert_eq!(ledger.close(), Account::default());
    }

    #[test]
    fn a_recording_can_only_get_shorter() {
        let calls: Vec<Record> = (0..10)
            .flat_map(|n| [start(1, A, 100 * n), stop(1, OCCLUDED, 100 * n + 1)])
            .collect();
        let mut ledger = ledger();
        file(&mut ledger, &calls);
        for until in [300, 700] {
            ledger.cut(until);
        }
        let account = ledger.close();
        assert_eq!(account.frames.len(), 4);
        assert_eq!(account.chains[&(Runtime::Dxgi, A)].not_visible, 4);

        // Also if the calls were filed long ago.
        let mut ledger = Ledger {
            late: 1,
            ..self::ledger()
        };
        file(&mut ledger, &calls);
        assert!(ledger.account.frames.len() > 4);
        ledger.cut(300);
        assert_eq!(ledger.close().frames.len(), 4);
    }

    #[test]
    fn events_that_come_too_late_are_never_matched_with_the_wrong_ones() {
        let mut ledger = Ledger {
            late: 2,
            ..ledger()
        };
        file(
            &mut ledger,
            &[
                start(1, A, 10),
                start(1, A, 30),
                stop(1, OK, 35),
                start(1, A, 50),
            ],
        );
        assert_eq!(ledger.recent.len(), 2);
        // The return of the first call, when that one is already filed without.
        file(&mut ledger, &[stop(1, OK, 15), start(1, A, 70)]);
        let account = ledger.close();
        assert_eq!(
            frames(&account),
            [
                (A, 10, None),
                (A, 30, Some(35)),
                (A, 50, None),
                (A, 70, None),
            ]
        );
        assert_eq!(account.strays, 1);
    }

    #[test]
    fn calls_that_are_no_frames_fill_neither_memory_nor_recording() {
        // Calls that are not matched yet count towards the limit.
        let mut ledger = Ledger {
            limit: 30,
            late: 16,
            ..ledger()
        };
        ledger.begin(0, i64::MAX);
        for n in 0..10_000 {
            // One frame in 1000 tries.
            let result = if n % 1000 == 999 { OK } else { STILL_DRAWING };
            file(
                &mut ledger,
                &[start(1, A, 10 * n), stop(1, result, 10 * n + 1)],
            );
            assert!(ledger.recent.len() < 32);
            assert_eq!(ledger.full_at(), None);
        }
        let account = ledger.close();
        assert_eq!(account.frames.len(), 10);
        assert_eq!(account.chains[&(Runtime::Dxgi, A)].still_drawing, 9_990);
        assert_eq!((account.returns, account.strays), (10_000, 0));
    }

    #[test]
    fn a_full_ledger_says_how_far_it_reaches() {
        let mut ledger = Ledger {
            limit: 2,
            ..ledger()
        };
        file(&mut ledger, &[start(1, A, 10), stop(1, OK, 11)]);
        assert_eq!(ledger.full_at(), None);
        file(&mut ledger, &[start(1, A, 20)]);
        assert_eq!(ledger.full_at(), Some(20));
        // The return of the last call still fits, but nothing after a call that does not.
        file(&mut ledger, &[stop(1, OK, 25)]);
        assert!(!ledger.start(present(1, A, 30)));
        file(&mut ledger, &[stop(1, DEVICE_REMOVED, 31)]);
        assert_eq!(ledger.full_at(), Some(25));
        let account = ledger.close();
        assert_eq!(frames(&account), [(A, 10, Some(11)), (A, 20, Some(25))]);
        assert_eq!(account.chains[&(Runtime::Dxgi, A)], Tally::default());
        assert_eq!(account.strays, 0);
    }

    #[test]
    fn a_monitoring_forgets_and_never_gets_full() {
        let mut ledger = Ledger {
            limit: 2,
            ..ledger()
        };
        ledger.begin(0, i64::MAX);
        ledger.keep_recent(6);
        for n in 0..1000 {
            file(&mut ledger, &[start(1, A, 10 * n), stop(1, OK, 10 * n + 1)]);
            assert!(ledger.recent.len() < 12);
            assert_eq!(ledger.full_at(), None);
        }
        assert!(ledger.account.frames.is_empty());
        let account = ledger.close();
        let frames = frames(&account);
        assert!((3..=6).contains(&frames.len()), "{frames:?}");
        assert_eq!(frames.last(), Some(&(A, 9_990, Some(9_991))));
        assert_eq!(account.forgotten + frames.len() as u64, 1000);
    }

    #[test]
    fn a_preview_holds_the_latest_frames_however_often_each_was_tried() {
        let mut ledger = Ledger {
            latest: 8,
            late: 6,
            ..Ledger::of_a_preview()
        };
        ledger.begin(0, i64::MAX);
        for n in 0..5_000 {
            // One frame in 50 tries, which is far more than what waits here.
            let result = if n % 50 == 49 { OK } else { STILL_DRAWING };
            file(
                &mut ledger,
                &[start(1, A, 10 * n), stop(1, result, 10 * n + 1)],
            );
            assert!(ledger.recent.len() < 12 && ledger.account.frames.len() < 10);
            assert_eq!(ledger.full_at(), None);
        }
        let copy = ledger.clone();
        assert_eq!(copy.newest(), Some(49_991));
        let account = copy.close();
        assert_eq!((account.returns, account.strays), (5_000, 0));
        assert_eq!(account.chains[&(Runtime::Dxgi, A)].still_drawing, 4_900);
        let shown = frames(&account);
        assert!((8..=10).contains(&shown.len()), "{shown:?}");
        for (frame, n) in shown.iter().rev().zip((49..5_000).rev().step_by(50)) {
            assert_eq!(*frame, (A, 10 * n, Some(10 * n + 1)));
        }
        // The original goes on.
        file(&mut ledger, &[start(1, A, 50_000), stop(1, OK, 50_001)]);
        assert_eq!(ledger.close().returns, 5_001);
    }

    #[test]
    fn calls_that_never_return_do_not_pile_up() {
        let mut ledger = Ledger {
            limit: usize::MAX,
            late: 1,
            ..ledger()
        };
        for thread in 0..500 {
            let swap_chain = u64::from(thread) % 100;
            file(&mut ledger, &[start(thread, swap_chain, i64::from(thread))]);
            assert!(ledger.open.len() <= MAX_OPEN);
            assert!(ledger.threads.len() <= MAX_OPEN);
        }
        let account = ledger.close();
        assert_eq!(account.frames.len(), 500);
        assert_eq!(account.chains.len(), 100);
    }

    #[test]
    fn countless_swap_chains_are_left_out_and_counted() {
        let mut ledger = Ledger {
            limit: usize::MAX,
            ..ledger()
        };
        ledger.begin(0, i64::MAX);
        let chains = MAX_SWAP_CHAINS as u64 + 3;
        // The first one presents again at the end.
        for (swap_chain, qpc) in (0..chains).chain([0]).zip((0..).step_by(10)) {
            file(
                &mut ledger,
                &[start(1, swap_chain, qpc), stop(1, OK, qpc + 1)],
            );
        }
        let account = ledger.close();
        assert_eq!(account.chains.len(), MAX_SWAP_CHAINS);
        assert_eq!(account.frames.len(), MAX_SWAP_CHAINS + 1);
        assert_eq!(account.left_out, 3);
    }
}
