//! One silent H.264 stream in a standard MP4. Timestamps come from the capture
//! clock, so a busy encoder may lose frames without stretching the recording.
use super::{
    FPS, MAX_SECONDS,
    frames::{Frame, Size},
    mf::MediaFoundation,
    runtime::Apartment,
    stream,
};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use windows::{Win32::Media::MediaFoundation::*, core::GUID};

pub(super) struct Movie {
    // Release the sink before MFShutdown and leave COM last.
    writer: IMFSinkWriter,
    stream: u32,
    size: Size,
    nv12: Vec<u8>,
    end: i64,
    frames: u32,
    failed: Arc<AtomicBool>,
    finalized: bool,
    mf: MediaFoundation,
    _apartment: Apartment,
}

impl Movie {
    pub fn open(file: File, size: Size) -> Result<Self> {
        ensure!(size.video()? == size, "Invalid video dimensions.");
        let apartment = Apartment::worker()?;
        let mf = MediaFoundation::start()?;
        let (bytes, failed) = stream::create(file);
        let writer = mf
            .writer(&bytes)
            .context("Cannot create the Windows MP4 writer.")?;
        let output = media_type(&mf, size, &MFVideoFormat_H264)?;
        let input = media_type(&mf, size, &MFVideoFormat_NV12)?;
        let bytes = size.pixels() * 3 / 2;
        // SAFETY: the type attributes have the types required by the H.264 MFT.
        // Only the video stream below is added. All COM objects remain live.
        let stream = unsafe {
            output.SetUINT32(&MF_MT_AVG_BITRATE, 8_000_000)?;
            // Baseline avoids B-frame reordering and the one-frame offset it
            // can introduce when the final frame covers a long static interval.
            output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
            let index = writer.AddStream(&output)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, size.width as u32)?;
            input.SetUINT32(&MF_MT_FIXED_SIZE_SAMPLES, 1)?;
            input.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
            input.SetUINT32(&MF_MT_SAMPLE_SIZE, bytes as u32)?;
            writer
                .SetInputMediaType(index, &input, None)
                .context("The Windows H.264 encoder cannot accept this frame size.")?;
            writer.BeginWriting()?;
            index
        };
        Ok(Self {
            writer,
            stream,
            size,
            nv12: vec![0; bytes],
            end: 0,
            frames: 0,
            failed,
            finalized: false,
            mf,
            _apartment: apartment,
        })
    }

    pub fn write(&mut self, frame: &Frame, start: Duration, end: Duration) -> Result<()> {
        ensure!(
            frame.size == self.size,
            "The window size changed. Capture discarded."
        );
        ensure!(
            end <= Duration::from_secs(MAX_SECONDS as u64) && self.frames < MAX_SECONDS * FPS,
            "Video limit reached."
        );
        let (start, end) = (ticks(start), ticks(end));
        ensure!(
            self.end == start && start < end,
            "Invalid video timestamps."
        );
        self.check_stream()?;
        frame.nv12(&mut self.nv12)?;
        let len = self.nv12.len() as u32;
        let buffer = self.mf.buffer(len)?;
        let sample = self.mf.sample()?;
        // SAFETY: the buffer has capacity len. The pointer is used only during
        // a successful lock, and no error path skips the matching unlock.
        unsafe {
            let mut dst = null_mut();
            let mut capacity = 0;
            buffer.Lock(&mut dst, Some(&mut capacity), None)?;
            let valid = !dst.is_null() && capacity >= len;
            if valid {
                std::ptr::copy_nonoverlapping(self.nv12.as_ptr(), dst, len as usize);
            }
            buffer.Unlock()?;
            ensure!(valid, "The video encoder returned an invalid buffer.");
            buffer.SetCurrentLength(len)?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(start)?;
            sample.SetSampleDuration(end - start)?;
            self.writer.WriteSample(self.stream, &sample)?;
        }
        self.frames += 1;
        self.end = end;
        self.check_stream()
    }

    fn check_stream(&self) -> Result<()> {
        ensure!(
            !self.failed.load(Ordering::Acquire),
            "The clip exceeded 80 MiB or the destination could not be written."
        );
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        ensure!(self.frames != 0, "The window produced no frames.");
        // SAFETY: this is the single synchronous finalization of a started writer.
        let result = unsafe { self.writer.Finalize() };
        self.finalized = true;
        self.check_stream()?;
        result.context("Windows could not finish the MP4 file.")
    }
}

impl Drop for Movie {
    fn drop(&mut self) {
        if !self.finalized {
            // SAFETY: the writer was started and still owns this stream.
            unsafe {
                let _ = self.writer.Flush(self.stream);
            }
        }
    }
}

fn media_type(mf: &MediaFoundation, size: Size, subtype: &GUID) -> Result<IMFMediaType> {
    let ty = mf.media_type()?;
    // SAFETY: the GUIDs are SDK constants. MF stores each pair as high and low DWORDs.
    unsafe {
        ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        ty.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        ty.SetUINT64(
            &MF_MT_FRAME_SIZE,
            pair(size.width as u32, size.height as u32),
        )?;
        ty.SetUINT64(&MF_MT_FRAME_RATE, pair(FPS, 1))?;
        ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        ty.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        ty.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT601.0 as u32)?;
        ty.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
    }
    Ok(ty)
}

fn pair(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

fn ticks(value: Duration) -> i64 {
    (value.as_nanos() / 100) as i64
}

#[cfg(test)]
pub(super) mod tests;
