//! Round-trip the production encoder through the Windows decoder. Only files
//! produced from solid synthetic bands inside the current test are opened.
use super::*;
use crate::game_media::output::Output;
use std::{path::Path, time::Duration};

fn bands(size: Size, swap: bool) -> Frame {
    let red = [0_u8, 0, 255, 255].repeat(size.width);
    let blue = [255_u8, 0, 0, 255].repeat(size.width);
    Frame::from_rows(size, size, |y| {
        if (y < size.height / 2) ^ swap {
            &red
        } else {
            &blue
        }
    })
    .unwrap()
}

#[test]
fn silent_mp4_decodes_with_real_timestamps_and_upright_colours() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let out = Output::create(dir.path(), "mp4")?;
    let size = Size::checked(320, 192)?;
    let mut movie = Movie::open(out.file().try_clone()?, size)?;
    // A deliberate gap exercises the timeline when a busy encoder drops frames.
    let ms = [0, 33, 67, 100, 133, 167, 200, 500, 750];
    for (n, times) in ms.windows(2).enumerate() {
        movie.write(
            &bands(size, n >= 4),
            Duration::from_millis(times[0]),
            Duration::from_millis(times[1]),
        )?;
    }
    movie.finish()?;
    out.sync()?;
    let path = out.publish()?;
    let file = std::fs::read(&path)?;
    assert_eq!(&file[4..8], b"ftyp");
    assert!(file.windows(4).any(|s| s == b"moov"));
    assert!(!file.windows(4).any(|s| s == b"soun"));
    let timing = decode(&path, size)?;
    assert_eq!(timing.len(), ms.len() - 1);
    for (n, &(pts, _, top, bottom)) in timing.iter().enumerate() {
        assert!((pts - ms[n] as i64 * 10_000).abs() <= 10_000, "{timing:?}");
        let (red, blue) = if n < 4 { (top, bottom) } else { (bottom, top) };
        assert!(red.abs_diff(82) < 8 && blue.abs_diff(41) < 8, "{timing:?}");
    }
    let (pts, duration, ..) = timing.last().unwrap();
    assert!((pts + duration - 7_500_000).abs() <= 10_000, "{timing:?}");
    Ok(())
}

#[test]
fn unaligned_window_size_has_a_decodable_visible_area() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let out = Output::create(dir.path(), "mp4")?;
    let size = Size::checked(639, 379)?.video()?;
    let mut movie = Movie::open(out.file().try_clone()?, size)?;
    movie.write(
        &bands(size, false),
        Duration::ZERO,
        Duration::from_millis(90),
    )?;
    movie.finish()?;
    out.sync()?;
    let path = out.publish()?;
    let frames = decode(&path, size)?;
    assert_eq!(frames.len(), 1);
    let (_, _, top, bottom) = frames[0];
    assert!(top.abs_diff(82) < 8 && bottom.abs_diff(41) < 8);
    Ok(())
}

#[test]
fn writer_rejects_zero_frames_changed_dimensions_and_nonmonotonic_timestamps() -> Result<()> {
    let size = Size::checked(320, 192)?;
    let mut movie = Movie::open(tempfile::tempfile()?, size)?;
    let short = Duration::from_millis(30);
    assert!(movie.write(&bands(size, false), short, short).is_err());
    assert!(
        movie
            .write(&bands(Size::checked(64, 64)?, false), Duration::ZERO, short)
            .is_err()
    );
    assert!(
        movie
            .write(&bands(size, false), Duration::ZERO, Duration::from_secs(61))
            .is_err()
    );
    assert!(movie.finish().is_err());
    Ok(())
}

pub(in crate::game_media) fn decode(path: &Path, size: Size) -> Result<Vec<(i64, i64, u8, u8)>> {
    let _apartment = Apartment::worker()?;
    let mf = MediaFoundation::start()?;
    let mut timing = Vec::new();
    // SAFETY: the reader opens only the temporary MP4 just created by this test.
    // All buffers are read only while locked, within the reported length.
    unsafe {
        let reader = mf.test_reader(path)?;
        let native = reader.GetNativeMediaType(0, 0)?;
        assert_eq!(native.GetGUID(&MF_MT_MAJOR_TYPE)?, MFMediaType_Video);
        assert_eq!(native.GetGUID(&MF_MT_SUBTYPE)?, MFVideoFormat_H264);
        assert_eq!(
            native.GetUINT64(&MF_MT_FRAME_SIZE)?,
            pair(size.width as u32, size.height as u32)
        );
        assert_eq!(
            reader.GetNativeMediaType(1, 0).unwrap_err().code(),
            MF_E_INVALIDSTREAMNUMBER
        );
        let ty = mf.media_type()?;
        ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        ty.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        reader.SetCurrentMediaType(0, None, &ty)?;
        for _ in 0..(MAX_SECONDS * FPS + 16) {
            let mut sample = None;
            let mut flags = 0;
            reader.ReadSample(0, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            assert_eq!(flags & MF_SOURCE_READERF_ERROR.0 as u32, 0);
            if let Some(sample) = sample {
                let buf = sample.ConvertToContiguousBuffer()?;
                let len = buf.GetCurrentLength()? as usize;
                ensure!(len >= size.pixels() * 3 / 2, "Incomplete decoded sample");
                let mut raw = null_mut();
                buf.Lock(&mut raw, None, None)?;
                let (top, bottom) = (*raw.add(size.pixels() / 4), *raw.add(3 * size.pixels() / 4));
                buf.Unlock()?;
                timing.push((
                    sample.GetSampleTime()?,
                    sample.GetSampleDuration()?,
                    top,
                    bottom,
                ));
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(timing);
            }
        }
    }
    anyhow::bail!("Decoder did not finish")
}
