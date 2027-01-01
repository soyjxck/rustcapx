//! Explicit interactive Windows smoke test. Never enumerate or use a foreground
//! window. The only candidate is our own non-activating test pattern.
use super::*;
use frames::Size;
use std::{
    fs,
    io::BufReader,
    sync::atomic::{AtomicUsize, Ordering},
};
use windows::{
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{PCWSTR, w},
};

const CLASS: PCWSTR = w!("RustCapXMediaSyntheticWindow");
static TICK: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn paint(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: standard WM_PAINT handling on our own window only. Every GDI
    // brush is deleted here and the paint DC is returned to the window.
    unsafe {
        if msg != WM_PAINT {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rect = RECT::default();
        if GetClientRect(hwnd, &mut rect).is_ok() {
            let split = rect.bottom / 2;
            let x = (TICK.fetch_add(1, Ordering::Relaxed) % 64) as i32;
            for (area, colour) in [
                (
                    RECT {
                        bottom: split,
                        ..rect
                    },
                    0x0000ff,
                ),
                (RECT { top: split, ..rect }, 0xff0000),
                (
                    RECT {
                        left: x,
                        top: 4,
                        right: x + 12,
                        bottom: 16,
                    },
                    0x00ff00,
                ),
            ] {
                let brush = CreateSolidBrush(COLORREF(colour));
                FillRect(dc, &area, brush);
                let _ = DeleteObject(brush.into());
            }
        }
        let _ = EndPaint(hwnd, &ps);
        LRESULT(0)
    }
}

struct Pattern {
    hwnd: Option<HWND>,
    instance: HINSTANCE,
}

impl Pattern {
    fn new() -> Result<Self> {
        // SAFETY: this class, its window and the message loop belong to this
        // test thread. SWP_NOACTIVATE and HWND_BOTTOM preserve user focus.
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let class = WNDCLASSW {
                hInstance: instance,
                lpszClassName: CLASS,
                lpfnWndProc: Some(paint),
                ..Default::default()
            };
            ensure!(
                RegisterClassW(&class) != 0,
                "Cannot register pattern window."
            );
            let mut pattern = Self {
                hwnd: None,
                instance,
            };
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS,
                w!("Synthetic colour bars"),
                WS_POPUP,
                8,
                8,
                320,
                192,
                None,
                None,
                Some(instance),
                None,
            )?;
            pattern.hwnd = Some(hwnd);
            SetWindowPos(
                hwnd,
                Some(HWND_BOTTOM),
                8,
                8,
                320,
                192,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
            pattern.repaint();
            Ok(pattern)
        }
    }

    fn repaint(&self) {
        // SAFETY: only the test-owned HWND is invalidated. In particular, never
        // call InvalidateRect with a null window after the close test.
        unsafe {
            if let Some(hwnd) = self.hwnd {
                let _ = InvalidateRect(Some(hwnd), None, false);
                let _ = UpdateWindow(hwnd);
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn close(&mut self) {
        if let Some(hwnd) = self.hwnd.take() {
            // SAFETY: the handle was created by this thread and is consumed once.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    fn wait(&mut self, mut job: Job, mut tick: impl FnMut(&mut Self, &Job)) -> Completion {
        let start = Instant::now();
        loop {
            self.repaint();
            tick(self, &job);
            if let Some(result) = job.poll() {
                return result;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(12),
                "Window smoke test timed out."
            );
            thread::sleep(Duration::from_millis(12));
        }
    }
}

impl Drop for Pattern {
    fn drop(&mut self) {
        self.close();
        // SAFETY: class registration succeeded and the only window is gone.
        unsafe {
            let _ = UnregisterClassW(CLASS, Some(self.instance));
        }
    }
}

fn check_private(path: &Path) -> Result<()> {
    let data = fs::read(path)?;
    let folder = path.parent().unwrap().to_string_lossy();
    for private in ["Synthetic colour bars", folder.as_ref()] {
        let utf16: Vec<_> = private.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(!data.windows(private.len()).any(|w| w == private.as_bytes()));
        assert!(!data.windows(utf16.len()).any(|w| w == utf16));
    }
    Ok(())
}

#[test]
#[ignore = "requires an interactive Windows session and draws a small synthetic window"]
fn only_our_window() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let mut pattern = Pattern::new()?;
    let hwnd = pattern.hwnd.unwrap();
    let stale = Choice::own_test_window(hwnd)?;
    // SAFETY: these changes affect only this thread's own test pattern.
    unsafe {
        SetWindowTextW(hwnd, w!("Updated synthetic pattern"))?;
    }
    assert!(
        stale.select().is_err(),
        "An obsolete picker entry must be rejected."
    );
    let stale_target = Choice::own_test_window(hwnd)?.select()?;
    // SAFETY: same owned test window.
    unsafe {
        SetWindowTextW(hwnd, w!("Synthetic colour bars"))?;
    }
    assert!(Job::start(&stale_target, folder.path(), Action::Screenshot).is_err());
    drop(stale_target);
    // Exercise full WinRT teardown between picker selections. A static
    // activation factory must never be reused after its apartment is gone.
    for _ in 0..4 {
        drop(Choice::own_test_window(hwnd)?.select()?);
    }
    let target = Choice::own_test_window(hwnd)?.select()?;
    assert_eq!(fs::read_dir(folder.path())?.count(), 0);

    let still = Job::start(&target, folder.path(), Action::Screenshot)?;
    let saved = pattern
        .wait(still, |_, _| {})?
        .context("Expected screenshot.")?;
    assert_eq!(saved.frames, 1);
    assert_eq!(saved.path.extension().unwrap(), "png");
    check_private(&saved.path)?;
    let mut reader = png::Decoder::new(BufReader::new(fs::File::open(&saved.path)?)).read_info()?;
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut data)?;
    let (w, h) = (info.width as usize, info.height as usize);
    assert_eq!([w, h], saved.dimensions);
    let sample = |y| &data[(y * w + w / 2) * 3..][..3];
    assert!(
        sample(h / 4)[0] > 220 && sample(h / 4)[2] < 35,
        "Expected red upper band."
    );
    assert!(
        sample(3 * h / 4)[2] > 220 && sample(3 * h / 4)[0] < 35,
        "Expected blue lower band."
    );

    drop(target);
    let target = Choice::own_test_window(hwnd)?.select()?;
    let clip = Action::Video { seconds: 4 };
    let job = Job::start(&target, folder.path(), clip)?;
    let saved = pattern
        .wait(job, |_, job| {
            if job.status().frames >= 6 {
                job.stop();
            }
        })?
        .context("Expected video.")?;
    assert_eq!(saved.path.extension().unwrap(), "mp4");
    check_private(&saved.path)?;
    assert!(saved.frames >= 6);
    let size = Size {
        width: saved.dimensions[0],
        height: saved.dimensions[1],
    };
    // The chooser owns an STA. Decode on a separate MTA like the encoder.
    let decoded = thread::scope(|scope| {
        scope
            .spawn(|| movie::tests::decode(&saved.path, size))
            .join()
            .unwrap()
    })?;
    assert_eq!(decoded.len(), saved.frames as usize);
    assert!(decoded.iter().all(|&(_, _, top, bottom)| top > bottom + 20));

    let job = Job::start(&target, folder.path(), clip)?;
    let discarded = pattern.wait(job, |_, j| {
        if j.status().frames >= 2 {
            j.discard();
        }
    })?;
    assert!(discarded.is_none());
    assert_eq!(fs::read_dir(folder.path())?.count(), 2);

    let job = Job::start(&target, folder.path(), clip)?;
    let mut resized = false;
    let result = pattern.wait(job, |_, j| {
        if !resized && j.status().frames >= 2 {
            // SAFETY: resize just our own pattern, preserving activation and Z order.
            unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    352,
                    192,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE,
                )
                .unwrap()
            };
            resized = true;
        }
    });
    assert!(
        resized && result.is_err(),
        "A resize must abort the pending file."
    );

    drop(target);
    let target = Choice::own_test_window(hwnd)?.select()?;
    let job = Job::start(&target, folder.path(), clip)?;
    let result = pattern.wait(job, |pattern, j| {
        if j.status().frames >= 2 {
            pattern.close();
        }
    });
    assert!(
        pattern.hwnd.is_none() && result.is_err(),
        "A closed window must abort the pending file."
    );
    assert!(Job::start(&target, folder.path(), Action::Screenshot).is_err());
    assert_eq!(
        fs::read_dir(folder.path())?.count(),
        2,
        "Only completed files may remain."
    );
    Ok(())
}
