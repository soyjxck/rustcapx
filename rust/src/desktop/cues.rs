//! Short, locally generated notification sounds. No files, shell or system volume changes.
#[derive(Clone, Copy)]
pub(super) enum Cue {
    Started,
    Saved,
    Failed,
}

#[cfg(windows)]
pub(super) fn play(cue: Cue) {
    use std::{
        sync::{
            OnceLock,
            mpsc::{SyncSender, sync_channel},
        },
        thread,
    };
    use windows_sys::Win32::Media::Audio::{PlaySoundA, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
    // Allocate at most one process-wide worker on first use. A slow audio
    // device must never stall the UI, trace shutdown or saving the recording.
    static AUDIO: OnceLock<Option<SyncSender<Cue>>> = OnceLock::new();
    if let Some(sender) = AUDIO.get_or_init(|| {
        let (tx, rx) = sync_channel(3);
        thread::Builder::new()
            .name("rustcapx-cues".into())
            .spawn(move || {
                for cue in rx {
                    let wav = sound(cue);
                    // SAFETY: SND_MEMORY uses a complete RIFF byte buffer. The
                    // synchronous call returns before the backing Vec is dropped.
                    unsafe {
                        PlaySoundA(
                            wav.as_ptr(),
                            std::ptr::null_mut(),
                            SND_MEMORY | SND_NODEFAULT | SND_SYNC,
                        );
                    }
                }
            })
            .ok()?;
        Some(tx)
    }) {
        let _ = sender.try_send(cue);
    }
}

#[cfg(not(windows))]
pub(super) fn play(_: Cue) {}

#[cfg(any(windows, test))]
fn sound(cue: Cue) -> Vec<u8> {
    // Mono, 16-bit PCM. A short fade on each end avoids hard discontinuities.
    const RATE: u32 = 16_000;
    let (hz, ms, repeat) = match cue {
        Cue::Started => (660., 80, false),
        Cue::Saved => (960., 135, false),
        Cue::Failed => (300., 85, true),
    };
    let count = RATE * ms / 1000;
    let gap = RATE / 25;
    let total = if repeat { count * 2 + gap } else { count };
    let bytes = total * 2;
    let mut buffer = Vec::with_capacity((44 + bytes) as usize);
    buffer.extend_from_slice(b"RIFF");
    buffer.extend((36 + bytes).to_le_bytes());
    buffer.extend_from_slice(b"WAVEfmt ");
    buffer.extend(16u32.to_le_bytes());
    buffer.extend([1, 0, 1, 0]);
    buffer.extend(RATE.to_le_bytes());
    buffer.extend((2 * RATE).to_le_bytes());
    buffer.extend([2, 0, 16, 0]);
    buffer.extend_from_slice(b"data");
    buffer.extend(bytes.to_le_bytes());
    for i in 0..total {
        let x = i % (count + gap);
        let fade = x.min((count - 1).saturating_sub(x)).min(128) as f64 / 128.;
        let phase = std::f64::consts::TAU * hz * x as f64 / RATE as f64;
        buffer.extend(((phase.sin() * fade * 4500.) as i16).to_le_bytes());
    }
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_are_distinct_bounded_waves_and_do_not_touch_the_audio_device() {
        let sounds = [Cue::Started, Cue::Saved, Cue::Failed].map(sound);
        assert!(sounds[0] != sounds[1] && sounds[1] != sounds[2] && sounds[0] != sounds[2]);
        for wav in sounds {
            let word = |i: usize| u32::from_le_bytes(wav[i..i + 4].try_into().unwrap()) as usize;
            assert_eq!(&wav[..4], b"RIFF");
            assert_eq!(&wav[8..16], b"WAVEfmt ");
            assert_eq!(&wav[36..40], b"data");
            assert_eq!(word(4) + 8, wav.len());
            assert_eq!(word(40) + 44, wav.len());
            assert!(word(40) < word(28) / 4);
            let frames: Vec<_> = wav[44..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|s| i16::from_le_bytes(*s))
                .collect();
            assert_eq!(frames.first(), Some(&0));
            assert_eq!(frames.last(), Some(&0));
            assert!(frames.iter().all(|s| s.unsigned_abs() <= 4500));
            assert!(frames.iter().any(|s| *s > 4000));
        }
    }
}
