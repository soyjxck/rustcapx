//! Reads the events of a session. Nothing here calls Windows.
//!
//! The layouts of `Present_Start` and `Present_Stop` are published, but Windows does not promise to
//! keep them, and the version number of an event is no proof: `SwapChain_Start` of the same
//! provider grew from 32 fields in Windows 10 1507 to 46 in Windows 11 26H2 and is still version 0.
//! So an event is only asked for where Windows describes it exactly as published
//! ([`Schema::matches`]), and every delivered one has to have that identity and that size.
//!
//! - Without `Present_Start` there is no capture, and a start that differs fails it instead of
//!   becoming a number.
//! - `Present_Stop` tells how a call ended. DXGI allows a starts-only fallback. D3D9 requires
//!   both manifest descriptions. A delivered return that differs is ignored and counted.
//!
//! Sources:
//! - Direct3D 9: the registered Microsoft-Windows-D3D9 manifest in d3d9.dll,
//!   Microsoft-Windows-Direct3D9/Analytic, task Present, version 0. Inspect the templates
//!   with `(Get-WinEvent -ListProvider Microsoft-Windows-D3D9).Events`.
//! - Descriptors of both DXGI events:
//!   <https://github.com/GameTechDev/PresentMon/blob/main/PresentData/ETW/Microsoft_Windows_DXGI.h>
//! - Packed payloads, that of the start for both pointer sizes:
//!   <https://github.com/GameTechDev/PresentMon/blob/v1.7.0/PresentData/ETW/Microsoft_Windows_DXGI.h>
//! - The registered manifest, with the same fields for both in every archived version from Windows
//!   10 1511 to Windows 11 26H2
//!   (<https://github.com/jdu2600/Windows10EtwEvents/blob/main/manifest/Microsoft-Windows-DXGI.tsv>,
//!   see its history) and in Windows 10 1507
//!   (<https://github.com/repnz/etw-providers-docs/blob/master/Manifests-Win10-10240/Microsoft-Windows-DXGI.xml>)
//! - Notices about lost events: <https://learn.microsoft.com/windows/win32/etw/rt-lostevent>,
//!   <https://learn.microsoft.com/windows/win32/etw/lost-event>

use super::calls::{Ledger, Present, Return, Runtime};

/// `Microsoft-Windows-DXGI`, the provider in `dxgi.dll`.
pub(super) const DXGI: u128 = 0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9;
/// `Microsoft-Windows-D3D9`, the provider in `d3d9.dll`.
pub(super) const D3D9: u128 = 0x783aca0a_790e_4d7f_8451_aa850511c6b9;
/// `Lost_Event`, under which ETW reports gaps in a real-time session.
pub(super) const LOST_EVENT: u128 = 0x6a399ae0_4bc6_4de9_870b_3657f8947e7e;

/// `TDH_INTYPE_UINT32` and `TDH_INTYPE_POINTER`, the only types among the fields.
const UINT32: u16 = 8;
const POINTER: u16 = 16;

/// `Present_Start`: the task `Present` (9) with the opcode `win:Start` (1).
pub(super) const PRESENT_START: Layout = Layout {
    runtime: Runtime::Dxgi,
    identity: Identity {
        id: 42,
        version: 0,
        opcode: 1,
        task: 9,
    },
    fields: &[
        ("pIDXGISwapChain", POINTER),
        ("Flags", UINT32),
        ("SyncInterval", UINT32),
        ("DirtyRects", UINT32),
        ("ScrollRects", UINT32),
    ],
};
/// `Present_Stop`: the same task with the opcode `win:Stop` (2).
pub(super) const PRESENT_STOP: Layout = Layout {
    runtime: Runtime::Dxgi,
    identity: Identity {
        id: 43,
        version: 0,
        opcode: 2,
        task: 9,
    },
    fields: &[("Result", UINT32)],
};
pub(super) const D3D9_START: Layout = Layout {
    runtime: Runtime::D3d9,
    identity: Identity {
        id: 1,
        version: 0,
        opcode: 1,
        task: 1,
    },
    fields: &[("pSwapchain", POINTER), ("Flags", UINT32)],
};
pub(super) const D3D9_STOP: Layout = Layout {
    runtime: Runtime::D3d9,
    identity: Identity {
        id: 2,
        version: 0,
        opcode: 2,
        task: 1,
    },
    fields: &[("Result", UINT32)],
};
/// Both providers use the keyword `Events` for these calls.
pub(super) const EVENTS: u64 = 0x2;

impl Runtime {
    pub(super) fn provider(self) -> u128 {
        match self {
            Self::Dxgi => DXGI,
            Self::D3d9 => D3D9,
        }
    }

    pub(super) fn layouts(self) -> (Layout, Layout) {
        match self {
            Self::Dxgi => (PRESENT_START, PRESENT_STOP),
            Self::D3d9 => (D3D9_START, D3D9_STOP),
        }
    }
}

/// The consumer only accepts events that passed the manifest checks and were enabled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Subscription {
    #[default]
    Disabled,
    Starts,
    Calls,
}

impl Subscription {
    pub(super) fn ids(self, runtime: Runtime) -> Vec<u16> {
        let (start, stop) = runtime.layouts();
        match self {
            Self::Disabled => Vec::new(),
            Self::Starts => vec![start.identity.id],
            Self::Calls => vec![start.identity.id, stop.identity.id],
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Providers {
    pub dxgi: Subscription,
    pub d3d9: Subscription,
}

impl Providers {
    #[cfg(test)]
    pub(super) const BOTH: Self = Self {
        dxgi: Subscription::Calls,
        d3d9: Subscription::Calls,
    };

    pub(super) fn subscription(self, runtime: Runtime) -> Subscription {
        match runtime {
            Runtime::Dxgi => self.dxgi,
            Runtime::D3d9 => self.d3d9,
        }
    }
}

/// An event as it is published.
#[derive(Debug, Clone, Copy)]
pub(super) struct Layout {
    pub runtime: Runtime,
    pub identity: Identity,
    /// The names and types of its fields in their order. Nothing separates them in an event.
    pub fields: &'static [(&'static str, u16)],
}

/// Tells the events of one provider apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Identity {
    pub id: u16,
    pub version: u8,
    pub opcode: u8,
    pub task: u16,
}

/// How this installation of Windows describes an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Schema {
    pub provider: u128,
    pub identity: Identity,
    pub keywords: u64,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Field {
    pub name: String,
    /// A `TDH_INTYPE_…` value.
    pub in_type: u16,
    /// A single value, as opposed to a structure, an array or a value with a length of its own.
    pub scalar: bool,
}

impl Schema {
    /// Whether this is the published event, and a session that asks for [`EVENTS`] receives it.
    pub(super) fn matches(&self, published: &Layout) -> bool {
        let fields = self
            .fields
            .iter()
            .map(|field| (field.name.as_str(), field.in_type, field.scalar));
        let expected = published
            .fields
            .iter()
            .map(|(name, in_type)| (*name, *in_type, true));
        self.provider == published.runtime.provider()
            && self.identity == published.identity
            && self.keywords & EVENTS != 0
            && fields.eq(expected)
    }
}

/// One delivered event, as far as this module reads it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Event<'a> {
    pub provider: u128,
    pub identity: Identity,
    /// The process and the thread that wrote the event.
    pub pid: u32,
    pub thread: u32,
    /// `QueryPerformanceCounter` at the time of the event.
    pub qpc: i64,
    /// Bytes of a pointer in the process that wrote the event, zero if the event does not say.
    pub pointer: usize,
    pub payload: &'a [u8],
}

/// What one capture has seen so far.
#[derive(Debug)]
pub(super) struct Recorder {
    pid: u32,
    pub providers: Providers,
    pub ledger: Ledger,
    /// The same calls for a preview, which cannot wait for the ledger.
    pub preview: Ledger,
    /// Calls that a preview can show. It never gets less, whatever becomes of the calls.
    pub received: u64,
    /// Notices about lost events.
    pub losses: u32,
    /// Returns that were not laid out as published.
    pub unreadable: u64,
    /// Why nothing recorded here may be used.
    pub fault: Option<&'static str>,
}

impl Recorder {
    /// Records no more frames than this.
    pub(super) fn new(pid: u32, limit: usize, providers: Providers) -> Self {
        Self {
            pid,
            providers,
            ledger: Ledger::new(limit),
            preview: Ledger::of_a_preview(),
            received: 0,
            losses: 0,
            unreadable: 0,
            fault: None,
        }
    }

    /// Tells when the recording begins and ends, see [`Ledger::begin`].
    pub(super) fn begin(&mut self, since: i64, until: i64) {
        self.ledger.begin(since, until);
        self.preview.begin(since, until);
    }

    /// The recording ends here already, and so does its preview.
    pub(super) fn cut(&mut self, until: i64) {
        self.ledger.cut(until);
        self.preview.cut(until);
    }

    /// Hands the ledger over. An event that comes even later finds one that takes nothing.
    pub(super) fn take_ledger(&mut self) -> Ledger {
        self.preview = Ledger::closed();
        std::mem::replace(&mut self.ledger, Ledger::closed())
    }

    /// Takes over the start or return of a call of the target, or a notice about lost events.
    /// Everything else is ignored: the session asks for nothing else, but ETW adds events about the
    /// trace itself.
    pub(super) fn record(&mut self, event: &Event<'_>) {
        // 32 lost events, 33 lost buffers, 34 a lost backing file. ETW delivers the notice before
        // the events of the buffer behind the gap.
        if event.provider == LOST_EVENT && (32..=34).contains(&event.identity.opcode) {
            self.losses = self.losses.saturating_add(1);
            return;
        }
        let runtime = match event.provider {
            DXGI => Runtime::Dxgi,
            D3D9 => Runtime::D3d9,
            _ => return,
        };
        let subscription = self.providers.subscription(runtime);
        if event.pid != self.pid || subscription == Subscription::Disabled {
            return;
        }
        let (start, stop) = runtime.layouts();
        if event.identity.id == start.identity.id {
            match read_start(event, &start, self.losses) {
                Some(present) => {
                    let is_shown = self.ledger.start(present);
                    self.preview.start(present);
                    self.received = self.received.wrapping_add(u64::from(is_shown));
                }
                None => {
                    self.fault = Some(match runtime {
                        Runtime::Dxgi => {
                            "A DXGI Present event was not laid out as published. \
                            The capture was given up because its numbers could be wrong"
                        }
                        Runtime::D3d9 => {
                            "A D3D9 Present event was not laid out as published. \
                            The capture was given up because its numbers could be wrong"
                        }
                    });
                }
            }
        } else if event.identity.id == stop.identity.id && subscription == Subscription::Calls {
            match read_stop(event, &stop, self.losses) {
                Some(returned) => {
                    self.ledger.stop(returned);
                    self.preview.stop(returned);
                }
                None => self.unreadable += 1,
            }
        }
    }
}

/// What a `Present_Start` says, or nothing if it is not exactly the published one.
fn read_start(event: &Event<'_>, layout: &Layout, losses: u32) -> Option<Present> {
    if event.identity != layout.identity || event.provider != layout.runtime.provider() {
        return None;
    }
    let (swap_chain, rest) = match event.pointer {
        8 => {
            let (address, rest) = event.payload.split_first_chunk::<8>()?;
            (u64::from_le_bytes(*address), rest)
        }
        4 => {
            let (address, rest) = event.payload.split_first_chunk::<4>()?;
            (u64::from(u32::from_le_bytes(*address)), rest)
        }
        _ => return None,
    };
    let (flags, rest) = rest.split_first_chunk::<4>()?;
    let sync_interval = match layout.runtime {
        Runtime::Dxgi => {
            let (interval, rectangles) = rest.split_first_chunk::<4>()?;
            // DirtyRects and ScrollRects are the last two fields.
            if rectangles.len() != 8 {
                return None;
            }
            Some(u32::from_le_bytes(*interval))
        }
        // There is no interval field. Never infer one from the flags.
        Runtime::D3d9 if rest.is_empty() => None,
        Runtime::D3d9 => return None,
    };
    Some(Present {
        runtime: layout.runtime,
        qpc: event.qpc,
        swap_chain,
        thread: event.thread,
        flags: u32::from_le_bytes(*flags),
        sync_interval,
        losses,
    })
}

/// The same for a `Present_Stop`, which looks alike for both pointer sizes.
fn read_stop(event: &Event<'_>, layout: &Layout, losses: u32) -> Option<Return> {
    let result: [u8; 4] = event.payload.try_into().ok()?;
    (event.provider == layout.runtime.provider() && event.identity == layout.identity).then(|| {
        Return {
            runtime: layout.runtime,
            qpc: event.qpc,
            thread: event.thread,
            result: u32::from_le_bytes(result),
            losses,
        }
    })
}

/// How Windows describes an event that is as published.
#[cfg(test)]
pub(super) fn described(layout: &Layout) -> Schema {
    Schema {
        provider: layout.runtime.provider(),
        identity: layout.identity,
        // Bit 63 stands for the provider's analytic channel.
        keywords: 0x8000_0000_0000_0002,
        fields: layout
            .fields
            .iter()
            .map(|(name, in_type)| Field {
                name: (*name).to_owned(),
                in_type: *in_type,
                scalar: true,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::calls::Call;
    use super::*;

    const PID: u32 = 4711;
    const THREAD: u32 = 815;

    /// `Present_Start` of a 64-bit process: swap chain 0x1F2E6D5C4B0, DXGI_PRESENT_ALLOW_TEARING,
    /// sync interval 0, two dirty rectangles, no scroll rectangle.
    const WIDE: [u8; 24] = [
        0xB0, 0xC4, 0xD5, 0xE6, 0xF2, 0x01, 0, 0, // pIDXGISwapChain
        0x00, 0x02, 0, 0, // Flags
        0, 0, 0, 0, // SyncInterval
        2, 0, 0, 0, // DirtyRects
        0, 0, 0, 0, // ScrollRects
    ];
    /// The same event of a 32-bit process: swap chain 0x0A1B2C3D, no flags, sync interval 1.
    const NARROW: [u8; 20] = [
        0x3D, 0x2C, 0x1B, 0x0A, // pIDXGISwapChain
        0, 0, 0, 0, // Flags
        1, 0, 0, 0, // SyncInterval
        0, 0, 0, 0, // DirtyRects
        0, 0, 0, 0, // ScrollRects
    ];
    /// `Present_Stop` with DXGI_ERROR_WAS_STILL_DRAWING.
    const REFUSED: [u8; 4] = [0x0A, 0x00, 0x7A, 0x88];

    fn event(payload: &[u8]) -> Event<'_> {
        Event {
            provider: DXGI,
            identity: PRESENT_START.identity,
            pid: PID,
            thread: THREAD,
            qpc: 1_000,
            pointer: 8,
            payload,
        }
    }

    fn stop(payload: &[u8]) -> Event<'_> {
        Event {
            identity: PRESENT_STOP.identity,
            qpc: 1_250,
            ..event(payload)
        }
    }

    fn notice(opcode: u8) -> Event<'static> {
        Event {
            provider: LOST_EVENT,
            identity: Identity {
                id: 0,
                version: 0,
                opcode,
                task: 0,
            },
            // ETW itself writes them, not the target.
            pid: 0,
            ..event(&[])
        }
    }

    fn recorder() -> Recorder {
        let mut recorder = Recorder::new(PID, 100, Providers::BOTH);
        recorder.ledger.begin(0, i64::MAX);
        recorder
    }

    fn record(events: &[Event<'_>]) -> Recorder {
        let mut recorder = recorder();
        for event in events {
            recorder.record(event);
        }
        recorder
    }

    /// The frames in the order of time.
    fn frames(recorder: Recorder) -> Vec<Call> {
        let mut frames = recorder.ledger.close().frames;
        frames.sort_by_key(|call| call.present.qpc);
        frames
    }

    fn d3d9_start(pointer: usize, payload: &[u8]) -> Event<'_> {
        Event {
            provider: D3D9,
            identity: D3D9_START.identity,
            pointer,
            ..event(payload)
        }
    }

    #[test]
    fn d3d9_has_only_a_pointer_and_flags_in_both_bitnesses() {
        for (pointer, payload, address) in [
            (4, &NARROW[..8], 0x0A1B_2C3D),
            (8, &WIDE[..12], 0x1F2_E6D5_C4B0),
        ] {
            let start = d3d9_start(pointer, payload);
            let end = Event {
                provider: D3D9,
                identity: D3D9_STOP.identity,
                pointer,
                ..stop(&[0; 4])
            };
            let recorder = record(&[start, end]);
            assert_eq!((recorder.fault, recorder.unreadable), (None, 0));
            let calls = frames(recorder);
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].present.chain(), (Runtime::D3d9, address));
            assert_eq!(calls[0].present.sync_interval, None);
            assert_eq!(calls[0].returned.unwrap().runtime, Runtime::D3d9);
            for invalid in [
                d3d9_start(0, payload),
                d3d9_start(pointer, &payload[..payload.len() - 1]),
                d3d9_start(pointer, &WIDE),
                Event {
                    identity: Identity {
                        task: 9,
                        ..start.identity
                    },
                    ..start
                },
            ] {
                let recorder = record(&[invalid]);
                assert!(recorder.fault.unwrap().contains("D3D9"));
                assert!(frames(recorder).is_empty());
            }
            let malformed = Event {
                payload: &[0; 8],
                ..end
            };
            let recorder = record(&[start, malformed]);
            assert_eq!(recorder.unreadable, 1);
            assert!(frames(recorder)[0].returned.is_none());
        }
    }

    #[test]
    fn callbacks_only_accept_the_requested_pid_provider_and_event_ids() {
        let start = d3d9_start(8, &WIDE[..12]);
        let filtered = record(&[
            Event {
                pid: PID + 1,
                ..start
            },
            Event {
                provider: DXGI,
                ..start
            },
            Event {
                provider: D3D9,
                ..event(&WIDE)
            },
            Event {
                provider: D3D9,
                ..stop(&REFUSED)
            },
        ]);
        assert_eq!(
            (filtered.fault, filtered.unreadable, filtered.received),
            (None, 0, 0)
        );

        let mut recorder = recorder();
        recorder.providers = Providers {
            dxgi: Subscription::Starts,
            d3d9: Subscription::Disabled,
        };
        recorder.record(&d3d9_start(0, &[]));
        recorder.record(&start);
        recorder.record(&event(&WIDE));
        recorder.record(&stop(&REFUSED));
        assert_eq!((recorder.fault, recorder.received), (None, 1));
        let calls = frames(recorder);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].returned, None);
    }

    #[test]
    fn d3d9_manifest_requires_its_own_provider_task_and_scalar_fields() {
        assert_eq!(D3D9_START.fields, &[("pSwapchain", 16), ("Flags", 8)]);
        assert_eq!(D3D9_STOP.fields, &[("Result", 8)]);
        for layout in [&D3D9_START, &D3D9_STOP] {
            let original = described(layout);
            assert!(original.matches(layout));
            let changes: [fn(&mut Schema); 8] = [
                |schema| schema.provider = DXGI,
                |schema| schema.identity.version += 1,
                |schema| schema.identity.task = 9,
                |schema| schema.identity.opcode += 1,
                |schema| schema.keywords = 1,
                |schema| schema.fields[0].name.push('x'),
                |schema| schema.fields[0].in_type = 10,
                |schema| schema.fields[0].scalar = false,
            ];
            for change in changes {
                let mut altered = original.clone();
                change(&mut altered);
                assert!(!altered.matches(layout), "{altered:?}");
            }
        }
    }

    #[test]
    fn reads_the_start_of_a_64_bit_process() {
        assert_eq!(
            read_start(&event(&WIDE), &PRESENT_START, 3),
            Some(Present {
                runtime: Runtime::Dxgi,
                qpc: 1_000,
                swap_chain: 0x1F2_E6D5_C4B0,
                thread: THREAD,
                flags: 0x200,
                sync_interval: Some(0),
                losses: 3,
            })
        );
    }

    #[test]
    fn reads_the_start_of_a_32_bit_process() {
        let narrow = Event {
            pointer: 4,
            ..event(&NARROW)
        };
        assert_eq!(
            read_start(&narrow, &PRESENT_START, 0),
            Some(Present {
                runtime: Runtime::Dxgi,
                qpc: 1_000,
                swap_chain: 0x0A1B_2C3D,
                thread: THREAD,
                flags: 0,
                sync_interval: Some(1),
                losses: 0,
            })
        );
    }

    #[test]
    fn reads_the_return_of_both() {
        for pointer in [4, 8] {
            let stop = Event {
                pointer,
                ..stop(&REFUSED)
            };
            assert_eq!(
                read_stop(&stop, &PRESENT_STOP, 2),
                Some(Return {
                    runtime: Runtime::Dxgi,
                    qpc: 1_250,
                    thread: THREAD,
                    result: 0x887A_000A,
                    losses: 2,
                })
            );
        }
    }

    #[test]
    fn a_start_and_its_return_become_one_call() {
        let recorder = record(&[event(&WIDE), stop(&[0; 4])]);
        assert_eq!(recorder.received, 1);
        assert_eq!((recorder.fault, recorder.unreadable), (None, 0));
        let frames = frames(recorder);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].present.swap_chain, 0x1F2_E6D5_C4B0);
        assert_eq!(frames[0].returned.map(|returned| returned.qpc), Some(1_250));

        // The same with a result that says that there was no frame.
        let refused = record(&[event(&WIDE), stop(&REFUSED)]);
        assert_eq!((refused.received, refused.unreadable), (1, 0));
        assert!(refused.ledger.close().frames.is_empty());
    }

    #[test]
    fn a_start_of_another_size_fails_the_capture() {
        let mut longer = WIDE.to_vec();
        longer.extend([0; 4]);
        for event in [
            event(&[]),
            event(&WIDE[..16]),
            event(&WIDE[..23]),
            event(&longer),
            // The right number of bytes for the other pointer size, or for none.
            event(&NARROW),
            Event {
                pointer: 4,
                ..event(&WIDE)
            },
            Event {
                pointer: 0,
                ..event(&WIDE)
            },
        ] {
            let recorder = record(&[event]);
            assert!(recorder.fault.is_some(), "{event:?}");
            assert_eq!(recorder.received, 0, "{event:?}");
            assert!(frames(recorder).is_empty(), "{event:?}");
        }
    }

    #[test]
    fn another_form_of_the_start_fails_the_capture() {
        for identity in [
            Identity {
                version: 1,
                ..PRESENT_START.identity
            },
            Identity {
                opcode: 2,
                ..PRESENT_START.identity
            },
            Identity {
                task: 10,
                ..PRESENT_START.identity
            },
        ] {
            let recorder = record(&[Event {
                identity,
                ..event(&WIDE)
            }]);
            assert!(recorder.fault.is_some(), "{identity:?}");
            assert!(frames(recorder).is_empty(), "{identity:?}");
        }
    }

    #[test]
    fn a_fault_stays_when_known_events_follow() {
        let recorder = record(&[event(&WIDE[..8]), event(&WIDE), stop(&[0; 4])]);
        assert!(recorder.fault.is_some());
    }

    #[test]
    fn a_return_that_cannot_be_read_only_costs_its_result() {
        let another = Identity {
            version: 1,
            ..PRESENT_STOP.identity
        };
        for unreadable in [
            stop(&[]),
            stop(&REFUSED[..3]),
            stop(&[0; 8]),
            Event {
                identity: another,
                ..stop(&REFUSED)
            },
        ] {
            let next = Event {
                qpc: 2_000,
                ..event(&WIDE)
            };
            let recorder = record(&[event(&WIDE), unreadable, next]);
            assert_eq!(recorder.fault, None, "{unreadable:?}");
            assert_eq!(recorder.unreadable, 1, "{unreadable:?}");
            let frames = frames(recorder);
            assert_eq!(frames.len(), 2, "{unreadable:?}");
            assert_eq!(frames[0].returned, None, "{unreadable:?}");
        }
    }

    #[test]
    fn everything_the_session_did_not_ask_for_is_ignored() {
        // The header event ETW makes up for every trace: EventTraceGuid, opcode 0.
        let header = Event {
            provider: 0x68fdd900_4a3e_11d1_84f4_0000f80464e3,
            identity: Identity {
                id: 0,
                version: 0,
                opcode: 0,
                task: 0,
            },
            pid: 0,
            ..event(&[1, 2, 3])
        };
        // PresentMultiplaneOverlay_Start, which looks almost like Present_Start.
        let planes = Event {
            identity: Identity {
                id: 55,
                task: 14,
                ..PRESENT_START.identity
            },
            ..event(&WIDE)
        };
        // Another process, even one whose thread seems to have the same ID.
        let foreign_start = Event {
            pid: PID + 1,
            ..event(&WIDE)
        };
        let foreign_stop = Event {
            pid: PID + 1,
            ..stop(&REFUSED)
        };
        // Not even a layout nobody knows matters when it comes from somewhere else.
        let another_provider = Event {
            provider: DXGI + 1,
            ..event(&WIDE[..3])
        };
        let recorder = record(&[
            header,
            planes,
            foreign_start,
            foreign_stop,
            another_provider,
        ]);
        assert_eq!((recorder.received, recorder.losses), (0, 0));
        assert_eq!((recorder.fault, recorder.unreadable), (None, 0));
        assert!(frames(recorder).is_empty());

        // The return of another process does not end a call of the target either.
        let recorder = record(&[event(&WIDE), foreign_stop]);
        assert_eq!(frames(recorder)[0].returned, None);
    }

    #[test]
    fn events_know_how_many_loss_notices_came_before_them() {
        let start = |qpc| Event {
            qpc,
            ..event(&WIDE)
        };
        let recorder = record(&[
            start(1),
            // Not one of the documented notices.
            notice(31),
            notice(35),
            start(2),
            notice(32),
            start(3),
            notice(33),
            notice(34),
            start(4),
        ]);
        assert_eq!(recorder.losses, 3);
        assert_eq!(recorder.fault, None);
        let losses: Vec<_> = frames(recorder)
            .iter()
            .map(|call| call.present.losses)
            .collect();
        assert_eq!(losses, [0, 0, 1, 3]);
    }

    #[test]
    fn tests_and_calls_outside_the_recording_are_no_news_for_a_preview() {
        let mut recorder = recorder();
        recorder.ledger.begin(500, 1_500);
        let mut test = WIDE;
        test[8] = 0x01;
        for (qpc, payload) in [(499, &WIDE), (600, &test), (700, &WIDE), (1_501, &WIDE)] {
            recorder.record(&Event {
                qpc,
                ..event(payload)
            });
        }
        assert_eq!(recorder.received, 1);
        assert_eq!(frames(recorder).len(), 1);
    }

    #[test]
    fn a_full_recorder_keeps_what_it_has_and_still_notices_faults() {
        let mut recorder = Recorder::new(PID, 2, Providers::BOTH);
        recorder.ledger.begin(0, i64::MAX);
        for qpc in 1..=3 {
            assert_eq!(recorder.ledger.full_at().is_some(), qpc == 3);
            recorder.record(&Event {
                qpc,
                ..event(&WIDE)
            });
        }
        assert_eq!(recorder.received, 2);
        assert_eq!(recorder.fault, None);
        recorder.record(&event(&[]));
        assert!(recorder.fault.is_some());
        let times: Vec<_> = frames(recorder)
            .iter()
            .map(|call| call.present.qpc)
            .collect();
        assert_eq!(times, [1, 2]);
    }

    #[test]
    fn only_the_published_schemas_match() {
        assert!(described(&PRESENT_START).matches(&PRESENT_START));
        assert!(described(&PRESENT_STOP).matches(&PRESENT_STOP));
        assert!(!described(&PRESENT_START).matches(&PRESENT_STOP));
        assert!(!described(&PRESENT_STOP).matches(&PRESENT_START));

        let changes: [fn(&mut Schema); 11] = [
            |schema| schema.identity.id = 55,
            |schema| schema.identity.version = 1,
            |schema| schema.identity.opcode = 2,
            |schema| schema.identity.task = 14,
            // Without this keyword the session would not receive the event.
            |schema| schema.keywords = 0x8000_0000_0000_0001,
            |schema| schema.fields.clear(),
            |schema| {
                schema.fields.pop();
            },
            |schema| {
                let extra = schema.fields[4].clone();
                schema.fields.push(extra);
            },
            |schema| schema.fields.swap(1, 2),
            // The same size in memory, but not the same meaning.
            |schema| schema.fields[2].name = "Interval".into(),
            |schema| schema.fields[3].scalar = false,
        ];
        for (index, change) in changes.iter().enumerate() {
            let mut schema = described(&PRESENT_START);
            change(&mut schema);
            assert!(!schema.matches(&PRESENT_START), "change {index}");
        }

        // TDH_INTYPE_UINT64
        for layout in [&PRESENT_START, &PRESENT_STOP] {
            let mut schema = described(layout);
            schema.fields.last_mut().unwrap().in_type = 10;
            assert!(!schema.matches(layout));
        }
        // An HRESULT by another name, or one of several.
        let mut schema = described(&PRESENT_STOP);
        schema.fields[0].name = "m_Ret".into();
        assert!(!schema.matches(&PRESENT_STOP));
        let mut schema = described(&PRESENT_STOP);
        schema.fields.push(schema.fields[0].clone());
        assert!(!schema.matches(&PRESENT_STOP));
    }
}
